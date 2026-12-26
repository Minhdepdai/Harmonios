// Clean Rust-first Objective-C Metal ABI bridge for Harmonios.
// Rewritten from scratch: zero legacy probe fixtures, zero C++ glass/encoder state,
// zero global spinlocks, zero O(N) handle-table scans.
// All GPU state, per-PID glass/blur registry, lossless encoder state replay,
// authoritative TextureMeta, and O(1) pending CB queues live in Rust (`runtime/src/gpu/`).

#include "ca_layer_renderer.h"
#include "ca_renderer_state.h"
#include "harmony_surface.h"
#include "metal_objc_ffi.h"
#include "render_performance.h"
#include "../platform/execution_probe/internal.h"
#include "../platform/execution_probe/session_state.h"
#include "hm_log.h"

#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstring>
#include <dlfcn.h>
#include <memory>
#include <mutex>
#if defined(__linux__) || defined(__OHOS__)
#include <sched.h>
#include <sys/resource.h>
#include <unistd.h>
#endif
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

using hm::graphics::CGPoint;
using hm::graphics::CGRect;
using hm::graphics::CGSize;
using hm::graphics::FacadeKind;
using hm::graphics::HandleEntry;
using hm::graphics::kFacadeCount;
using hm::graphics::ObjcMethodDescription;
using hm::graphics::RenderGeometry;
using hm::graphics::RendererSessionState;
using hm::graphics::RuntimeApi;

namespace {

struct MTLOrigin { uint64_t x, y, z; };
struct MTLSize { uint64_t width, height, depth; };
struct MTLRegion { MTLOrigin origin; MTLSize size; };
struct MTLViewport { double originX, originY, width, height, znear, zfar; };
struct MTLScissorRect { uint64_t x, y, width, height; };
struct MTLClearColor { double red, green, blue, alpha; };
struct NSRange { uint64_t location, length; };
struct MTLResourceID { uint64_t _impl; };
struct MTLTextureSwizzleChannels { uint8_t red, green, blue, alpha; };

struct MethodEntry {
    const char *sel;
    void *imp;
    const char *types;
};

constexpr const char *kFacadeNames[kFacadeCount] = {
    "HMRealMetalDevice", "HMRealMetalTexture", "HMRealMetalCommandQueue",
    "HMRealMetalCommandBuffer", "HMRealMetalLibrary", "HMRealMetalFunction",
    "HMRealMetalRenderPipeline", "HMRealMetalBuffer", "HMRealMetalRenderEncoder",
    "HMRealMetalSampler", "HMRealMetalBlitEncoder", "HMRealMetalDepthStencil",
    "HMRealMetalComputePipeline", "HMRealMetalComputeEncoder"
};

extern "C" void GuestWaitLeave();
extern "C" void GuestWaitEnter();
extern "C" void hm_vpm_pin_perf_cores(int tid);

struct ScopedGuestWaitRelease {
    bool active;
    explicit ScopedGuestWaitRelease(bool enable = true) : active(enable) {
        if (active) GuestWaitLeave();
    }
    ~ScopedGuestWaitRelease() {
        if (active) GuestWaitEnter();
    }
};

RendererSessionState &R() { return *hm::probe::CurrentSession().renderer; }
uint32_t CurrentPid() { return static_cast<uint32_t>(hm::probe::CurrentSession().logicalPid); }
static std::atomic<uint32_t> g_backboardPid {0};

static inline bool IsBackboardProcess() {
    const uint32_t bbPid = g_backboardPid.load(std::memory_order_relaxed);
    return bbPid != 0 && CurrentPid() == bbPid;
}
static std::atomic<uint64_t> g_bbEncUs {0};
static std::atomic<uint64_t> g_bbEncRustUs {0};
static std::atomic<uint64_t> g_bbDrawUs {0};
static std::atomic<uint64_t> g_bbEndUs {0};
static std::atomic<uint64_t> g_bbCommitUs {0};
static std::atomic<uint64_t> g_bbSetUs {0};
static std::atomic<uint64_t> g_bbResTexUs {0};
static std::atomic<uint64_t> g_bbResIosurfUs {0};
static std::atomic<uint64_t> g_bbResBufUs {0};
static std::atomic<uint64_t> g_bbResPipeUs {0};

struct ScopedBbTimer {
    std::atomic<uint64_t> *target = nullptr;
    std::chrono::steady_clock::time_point t0;
    ScopedBbTimer(uint32_t pid, std::atomic<uint64_t> &counter) {
        const uint32_t bbPid = g_backboardPid.load(std::memory_order_relaxed);
        if (bbPid != 0 && pid == bbPid) {
            target = &counter;
            t0 = std::chrono::steady_clock::now();
        }
    }
    ~ScopedBbTimer() {
        if (target) {
            const auto us = static_cast<uint64_t>(
                std::chrono::duration_cast<std::chrono::microseconds>(
                    std::chrono::steady_clock::now() - t0).count());
            target->fetch_add(us, std::memory_order_relaxed);
        }
    }
};

std::string LastRustError() {
    const char *e = hm_metal_objc_last_error();
    return (e && *e) ? std::string(e) : std::string("unknown-metal-error");
}

template <typename Fn>
Fn GuestFn(uint64_t addr) {
    return reinterpret_cast<Fn>(static_cast<uintptr_t>(addr));
}

// ---- Guest ObjC Messaging (per-session cacheBase, lock-free TLS cache!) ----
using MsgSendFn = void *(*)(void *, void *, ...);

struct TlsObjcCache {
    RendererSessionState *session = nullptr;
    MsgSendFn msgSend = nullptr;
    using GetIdFn = uint32_t (*)(void *);
    GetIdFn iosurfaceGetId = nullptr;
    bool iosurfaceGetIdChecked = false;
    struct PtrSlot { const char *key = nullptr; void *val = nullptr; };
    std::array<PtrSlot, 256> sels {};
    std::array<PtrSlot, 32> classes {};
    struct RenderPassSels {
        bool ready = false;
        void *colorAttachments = nullptr;
        void *descAtIdx = nullptr;
        void *objAtIdx = nullptr;
        void *texture = nullptr;
        void *level = nullptr;
        void *slice = nullptr;
        void *depthPlane = nullptr;
        void *loadAction = nullptr;
        void *storeAction = nullptr;
        void *clearColor = nullptr;
        void *resolveTexture = nullptr;
        void *resolveLevel = nullptr;
        void *resolveSlice = nullptr;
        void *resolveDepthPlane = nullptr;
        void *cls = nullptr;
        void *respondsToSel = nullptr;
        void *depthAttachment = nullptr;
        void *clearDepth = nullptr;
        void *stencilAttachment = nullptr;
        void *clearStencil = nullptr;
        void *rtArrayLength = nullptr;
        void *rtWidth = nullptr;
        void *rtHeight = nullptr;
        void *defRasterSamples = nullptr;
    } rpSels;
};
thread_local TlsObjcCache t_objcCache {};

inline TlsObjcCache &GetTlsObjcCache(RendererSessionState *sess) {
    if (__builtin_expect(t_objcCache.session != sess, 0)) {
        t_objcCache.session = sess;
        t_objcCache.msgSend = nullptr;
        t_objcCache.iosurfaceGetId = nullptr;
        t_objcCache.iosurfaceGetIdChecked = false;
        t_objcCache.sels.fill({});
        t_objcCache.classes.fill({});
        t_objcCache.rpSels = {};
    }
    return t_objcCache;
}

MsgSendFn GetMsgSend() {
    auto &c = GetTlsObjcCache(&R());
    if (__builtin_expect(!c.msgSend, 0)) {
        c.msgSend = GuestFn<MsgSendFn>(hm::probe::GuestObjcRuntimeSymbol("_objc_msgSend"));
    }
    return c.msgSend;
}

void *Sel(const char *name) {
    if (!name) return nullptr;
    auto *sess = &R();
    auto &c = GetTlsObjcCache(sess);
    const size_t idx = (reinterpret_cast<uintptr_t>(name) >> 3) & (c.sels.size() - 1);
    if (__builtin_expect(c.sels[idx].key == name && c.sels[idx].val != nullptr, 1)) {
        return c.sels[idx].val;
    }
    auto &rt = sess->runtime;
    void *s = rt.sel_registerName ? rt.sel_registerName(name) : nullptr;
    if (s) {
        c.sels[idx] = {name, s};
    }
    return s;
}

void *Cls(const char *name) {
    if (!name) return nullptr;
    auto *sess = &R();
    auto &c = GetTlsObjcCache(sess);
    const size_t idx = (reinterpret_cast<uintptr_t>(name) >> 3) & (c.classes.size() - 1);
    if (__builtin_expect(c.classes[idx].key == name && c.classes[idx].val != nullptr, 1)) {
        return c.classes[idx].val;
    }
    auto &rt = sess->runtime;
    void *cls = rt.objc_getClass ? rt.objc_getClass(name) : nullptr;
    if (cls) {
        c.classes[idx] = {name, cls};
    }
    return cls;
}

template <typename Ret = void *, typename... Args>
Ret Msg(void *obj, const char *selName, Args... args) {
    if (!obj) return Ret{};
    void *s = Sel(selName);
    if (!s) return Ret{};
    hm::probe::SyncCurrentGuestX18();
    auto fn = reinterpret_cast<Ret (*)(void *, void *, Args...)>(GetMsgSend());
    Ret out = fn(obj, s, args...);
    hm::probe::SyncCurrentGuestX18();
    return out;
}

template <typename... Args>
void MsgVoid(void *obj, const char *selName, Args... args) {
    if (!obj) return;
    void *s = Sel(selName);
    if (!s) return;
    hm::probe::SyncCurrentGuestX18();
    auto fn = reinterpret_cast<void (*)(void *, void *, Args...)>(GetMsgSend());
    fn(obj, s, args...);
    hm::probe::SyncCurrentGuestX18();
}

bool Responds(void *obj, const char *selName) {
    if (!obj) return false;
    void *s = Sel(selName);
    if (!s) return false;
    return Msg<bool>(obj, "respondsToSelector:", s);
}

void *NsString(const char *utf8) {
    if (!utf8) return nullptr;
    void *nsCls = Cls("NSString");
    return nsCls ? Msg<void *>(nsCls, "stringWithUTF8String:", utf8) : nullptr;
}

std::string FromNsString(void *ns) {
    if (!ns) return {};
    const char *s = Msg<const char *>(ns, "UTF8String");
    return s ? std::string(s) : std::string();
}

void *Autorelease(void *obj) {
    return obj ? Msg<void *>(obj, "autorelease") : nullptr;
}

void *MakeNSError(const std::string &msg) {
    void *errCls = Cls("NSError");
    void *dictCls = Cls("NSDictionary");
    if (!errCls || !dictCls) return nullptr;
    void *domain = NsString("HarmoniosMetal");
    void *key = NsString("NSLocalizedDescription");
    void *val = NsString(msg.c_str());
    void *info = (key && val) ? Msg<void *>(dictCls, "dictionaryWithObject:forKey:", val, key) : nullptr;
    return Msg<void *>(errCls, "errorWithDomain:code:userInfo:", domain, static_cast<int64_t>(1), info);
}

// ---- Lock-Free Thread-Local Fast Handle Cache ----
struct FastSlot {
    void *obj = nullptr;
    uint64_t handle = 0;
    FacadeKind kind = FacadeKind::Count;
    uint64_t gen = 0;
    bool hasNoCopy = false;
};
constexpr size_t kFastCacheSize = 256;
std::array<std::atomic<uint64_t>, static_cast<size_t>(FacadeKind::Count)> gKindCacheGen {};
thread_local std::array<FastSlot, kFastCacheSize> t_fastCache {};

inline void InitKindCacheGensOnce() {
    static std::once_flag s_once;
    std::call_once(s_once, []() {
        for (auto &g : gKindCacheGen) {
            g.store(1, std::memory_order_relaxed);
        }
    });
}

void InvalidateHandleCache(FacadeKind kind = FacadeKind::Count) {
    InitKindCacheGensOnce();
    const size_t idx = static_cast<size_t>(kind);
    if (idx < gKindCacheGen.size()) {
        gKindCacheGen[idx].fetch_add(1, std::memory_order_release);
    } else {
        for (auto &g : gKindCacheGen) {
            g.fetch_add(1, std::memory_order_release);
        }
    }
}

inline size_t FastCacheSlot(void *obj) {
    const uintptr_t p = reinterpret_cast<uintptr_t>(obj);
    return ((p >> 4) ^ (p >> 12)) & (kFastCacheSize - 1);
}

bool LookupHandle(void *obj, uint64_t &outHandle, FacadeKind &outKind, bool *outHasNoCopy = nullptr) {
    if (!obj) {
        outHandle = 0;
        outKind = FacadeKind::Count;
        if (outHasNoCopy) *outHasNoCopy = false;
        return false;
    }
    InitKindCacheGensOnce();
    FastSlot &slot = t_fastCache[FastCacheSlot(obj)];
    if (slot.obj == obj) {
        const size_t kIdx = static_cast<size_t>(slot.kind);
        if (kIdx < gKindCacheGen.size() &&
            slot.gen == gKindCacheGen[kIdx].load(std::memory_order_acquire)) {
            outHandle = slot.handle;
            outKind = slot.kind;
            if (outHasNoCopy) *outHasNoCopy = slot.hasNoCopy;
            return true;
        }
    }
    bool hasNoCopy = false;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto it = R().handles.find(obj);
        if (it == R().handles.end()) {
            outHandle = 0;
            outKind = FacadeKind::Count;
            if (outHasNoCopy) *outHasNoCopy = false;
            return false;
        }
        outHandle = it->second.handle;
        outKind = it->second.kind;
        hasNoCopy = (it->second.noCopyPtr != nullptr && it->second.noCopyBufHandle != 0 && it->second.noCopyCopyLen > 0);
    }
    const size_t kIdx = static_cast<size_t>(outKind);
    const uint64_t gen = (kIdx < gKindCacheGen.size())
        ? gKindCacheGen[kIdx].load(std::memory_order_acquire)
        : 0;
    slot = {obj, outHandle, outKind, gen, hasNoCopy};
    if (outHasNoCopy) *outHasNoCopy = hasNoCopy;
    return true;
}

uint64_t HandleOf(void *obj) {
    uint64_t h = 0;
    FacadeKind k = FacadeKind::Count;
    return LookupHandle(obj, h, k) ? h : 0;
}

static uint64_t HashNoCopyBytes(const uint8_t *src, size_t len) {
    uint64_t h = 0xcbf29ce484222325ULL ^ static_cast<uint64_t>(len);
    size_t i = 0;
    for (; i + 8 <= len; i += 8) {
        uint64_t w = 0;
        std::memcpy(&w, src + i, sizeof(w));
        h ^= w;
        h *= 0x100000001b3ULL;
    }
    for (; i < len; ++i) {
        h ^= src[i];
        h *= 0x100000001b3ULL;
    }
    return h;
}

void SyncNoCopyIfNeeded(void *obj, bool hasNoCopy) {
    if (__builtin_expect(!hasNoCopy || !obj, 1)) return;
    const uint8_t *srcPtr = nullptr;
    uint8_t *dstPtr = nullptr;
    uint64_t dstLen = 0;
    uint64_t bufH = 0;
    uint64_t off = 0;
    uint64_t copyLen = 0;
    uint64_t prevHash = 0;
    bool syncedOnce = false;
    bool dirty = true;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto it = R().handles.find(obj);
        if (it == R().handles.end() || !it->second.noCopyPtr || !it->second.noCopyBufHandle || it->second.noCopyCopyLen == 0) {
            return;
        }
        srcPtr = reinterpret_cast<const uint8_t *>(it->second.noCopyPtr);
        bufH = it->second.noCopyBufHandle;
        off = it->second.noCopyCopyOffset;
        copyLen = it->second.noCopyCopyLen;
        dstPtr = reinterpret_cast<uint8_t *>(it->second.noCopyDstPtr);
        dstLen = it->second.noCopyDstLen;
        prevHash = it->second.noCopyLastHash;
        syncedOnce = it->second.noCopySyncedOnce;
        dirty = it->second.noCopyDirty;
    }
    if (!dstPtr || dstLen == 0) {
        dstPtr = reinterpret_cast<uint8_t *>(hm_metal_objc_buffer_contents(bufH));
        dstLen = hm_metal_objc_buffer_length(bufH);
        if (!dstPtr || off >= dstLen) return;
        std::lock_guard<std::mutex> lock(R().handleMutex);
        if (auto it = R().handles.find(obj); it != R().handles.end()) {
            it->second.noCopyDstPtr = dstPtr;
            it->second.noCopyDstLen = dstLen;
        }
    }
    if (off >= dstLen) return;
    const uint64_t clamped = std::min<uint64_t>(copyLen, dstLen - off);
    if (clamped == 0) return;
    const uint64_t hash = HashNoCopyBytes(srcPtr + off, static_cast<size_t>(clamped));
    if (syncedOnce && !dirty && hash == prevHash) {
        return;
    }
    std::memcpy(dstPtr + off, srcPtr + off, static_cast<size_t>(clamped));
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        if (auto it = R().handles.find(obj); it != R().handles.end()) {
            it->second.noCopyLastHash = hash;
            it->second.noCopySyncedOnce = true;
            it->second.noCopyDirty = false;
        }
    }
}

uint64_t HandleOfSynced(void *obj) {
    uint64_t h = 0;
    FacadeKind k = FacadeKind::Count;
    bool hasNoCopy = false;
    if (!LookupHandle(obj, h, k, &hasNoCopy)) return 0;
    if (__builtin_expect(hasNoCopy, 0)) {
        SyncNoCopyIfNeeded(obj, true);
    }
    return h;
}

FacadeKind KindOf(void *obj) {
    uint64_t h = 0;
    FacadeKind k = FacadeKind::Count;
    return LookupHandle(obj, h, k) ? k : FacadeKind::Count;
}

void ReleaseRustHandle(FacadeKind kind, uint64_t handle) {
    if (!handle) return;
    switch (kind) {
        case FacadeKind::Device: hm_metal_objc_device_release(handle); break;
        case FacadeKind::Texture:
            hm_gpu_texture_unregister(handle);
            hm_metal_objc_texture_release(handle);
            break;
        case FacadeKind::Queue: hm_metal_objc_queue_release(handle); break;
        case FacadeKind::CommandBuffer: hm_metal_objc_command_buffer_release(handle); break;
        case FacadeKind::Library: hm_metal_objc_library_release(handle); break;
        case FacadeKind::Function: hm_metal_objc_function_release(handle); break;
        case FacadeKind::Pipeline: hm_metal_objc_pipeline_release(handle); break;
        case FacadeKind::Buffer: hm_metal_objc_buffer_release(handle); break;
        case FacadeKind::RenderEncoder: hm_metal_objc_encoder_release(handle); break;
        case FacadeKind::Sampler: hm_metal_objc_sampler_release(handle); break;
        case FacadeKind::BlitEncoder: hm_metal_objc_blit_release(handle); break;
        case FacadeKind::DepthStencil: hm_metal_objc_depth_stencil_release(handle); break;
        case FacadeKind::ComputePipeline: hm_metal_objc_compute_pipeline_release(handle); break;
        case FacadeKind::ComputeEncoder: hm_metal_objc_compute_release(handle); break;
        default: break;
    }
}

void *MakeFacade(FacadeKind kind, uint64_t handle, void *parent = nullptr) {
    if (!handle) return nullptr;
    void *cls = R().facadeClasses[static_cast<size_t>(kind)];
    if (!cls) {
        ReleaseRustHandle(kind, handle);
        return nullptr;
    }
    void *obj = Msg<void *>(cls, "alloc");
    if (!obj) {
        ReleaseRustHandle(kind, handle);
        return nullptr;
    }
    void *retainedParent = parent ? Msg<void *>(parent, "retain") : nullptr;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        HandleEntry entry {};
        entry.kind = kind;
        entry.handle = handle;
        entry.parent = retainedParent;
        R().handles[obj] = std::move(entry);
    }
    // New ObjC object cannot have a stale cache entry (FacadeDealloc already
    // invalidated any previously freed pointer). Populate TLS cache directly
    // instead of wiping the entire cache on every encoder/command buffer!
    InitKindCacheGensOnce();
    const size_t kIdx = static_cast<size_t>(kind);
    const uint64_t gen = (kIdx < gKindCacheGen.size())
        ? gKindCacheGen[kIdx].load(std::memory_order_acquire)
        : 0;
    t_fastCache[FastCacheSlot(obj)] = {obj, handle, kind, gen};
    return obj;
}

uint64_t TakeHandle(void *obj, FacadeKind expectedKind) {
    uint64_t h = 0;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto it = R().handles.find(obj);
        if (it != R().handles.end() && it->second.kind == expectedKind) {
            h = it->second.handle;
            it->second.handle = 0;
        }
    }
    if (h) {
        // Encoders are thread-confined; clearing the single TLS slot avoids
        // thrashing the entire handle cache on every render pass endEncoding!
        if (expectedKind == FacadeKind::RenderEncoder ||
            expectedKind == FacadeKind::BlitEncoder ||
            expectedKind == FacadeKind::ComputeEncoder) {
            auto &slot = t_fastCache[FastCacheSlot(obj)];
            if (slot.obj == obj) slot.obj = nullptr;
        } else {
            InvalidateHandleCache(expectedKind);
        }
    }
    return h;
}

static uint8_t DetectGlassSentinelId(const uint8_t *b, size_t len, uint64_t w, uint64_t h, uint64_t bpr) {
    if (!b || w != 2 || h != 2 || bpr < 8 || len < bpr + 8) return 0;
    const uint8_t *px[4] = {b, b + 4, b + bpr, b + bpr + 4};
    if (px[0][0] == 0x48 && px[0][1] == 0x4D && px[0][3] == 0xFF && px[0][2] >= 1 && px[0][2] <= 254) {
        const uint8_t id = px[0][2];
        for (int i = 1; i < 4; ++i)
            if (px[i][0] != 0x48 || px[i][1] != 0x4D || px[i][2] != id || px[i][3] != 0xFF) return 0;
        return id;
    }
    if (px[0][2] == 0x48 && px[0][1] == 0x4D && px[0][3] == 0xFF && px[0][0] >= 1 && px[0][0] <= 254) {
        const uint8_t id = px[0][0];
        for (int i = 1; i < 4; ++i)
            if (px[i][0] != id || px[i][1] != 0x4D || px[i][2] != 0x48 || px[i][3] != 0xFF) return 0;
        return id;
    }
    return 0;
}

// Forward declarations
bool DrainReadyCommandBuffers();
void EnsureMetalLayerBridge();

// ---- Common Fallback & Lifecycle ----
void FacadeDealloc(void *self, void *) {
    HandleEntry entry {};
    bool found = false;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto it = R().handles.find(self);
        if (it != R().handles.end()) {
            entry = std::move(it->second);
            R().handles.erase(it);
            found = true;
        }
    }
    if (found) {
        InvalidateHandleCache(entry.kind);
        ReleaseRustHandle(entry.kind, entry.handle);
        if (entry.label) MsgVoid(entry.label, "release");
        if (entry.parent) MsgVoid(entry.parent, "release");
        if (entry.iosurface) MsgVoid(entry.iosurface, "release");
        if (entry.parentBuffer) MsgVoid(entry.parentBuffer, "release");
        if (entry.parentTexture) MsgVoid(entry.parentTexture, "release");
        for (void *d : entry.presentDrawables) {
            if (d) MsgVoid(d, "release");
        }
    }
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}

void *FacadeMethodSig(void *self, void *, void *sel) {
    static std::atomic<uint32_t> s_unimplLogs {0};
    if (sel && s_unimplLogs.fetch_add(1, std::memory_order_relaxed) < 30) {
        const char *sname = R().runtime.sel_getName ? R().runtime.sel_getName(sel) : "?";
        const char *cname = (R().runtime.object_getClass && R().runtime.class_getName)
            ? R().runtime.class_getName(R().runtime.object_getClass(self)) : "?";
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "Unimplemented Metal selector: -[%{public}s %{public}s] pid=%{public}u",
            cname ? cname : "?", sname ? sname : "?", CurrentPid());
    }
    void *sigCls = Cls("NSMethodSignature");
    if (!sigCls || !sel) return nullptr;
    return Msg<void *>(sigCls, "signatureWithObjCTypes:", "v@:");
}

void FacadeForwardInv(void *, void *, void *) {}

uint64_t RetZeroU64(void *, void *) { return 0; }
uint64_t RetOneU64(void *, void *) { return 1; }
uint64_t Ret256U64(void *, void *) { return 256; }
bool RetFalse(void *, void *) { return false; }
bool RetTrue(void *, void *) { return true; }
uint8_t DeviceSupportsMemorylessRenderTargets(void *, void *) {
    return 0;
}
void *RetNil(void *, void *) { return nullptr; }
void NoOpVoid(void *, void *) {}
void NoOpObj(void *, void *, void *) {}
void NoOpU64(void *, void *, uint64_t) {}
void NoOpU64U64(void *, void *, uint64_t, uint64_t) {}
void NoOpU64x3(void *, void *, uint64_t, uint64_t, uint64_t) {}
void NoOpF3(void *, void *, float, float, float) {}
void NoOpObjU64(void *, void *, void *, uint64_t) {}
void NoOpObjU64U64(void *, void *, void *, uint64_t, uint64_t) {}
void NoOpObjU64U64U64(void *, void *, void *, uint64_t, uint64_t, uint64_t) {}

void *CommonParent(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.parent : nullptr;
}

void *CommonLabel(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.label : nullptr;
}

void CommonSetLabel(void *self, void *, void *label) {
    void *ret = label ? Msg<void *>(label, "retain") : nullptr;
    void *prev = nullptr;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto it = R().handles.find(self);
        if (it != R().handles.end()) {
            prev = it->second.label;
            it->second.label = ret;
            ret = nullptr;
        }
    }
    if (ret) MsgVoid(ret, "release");
    if (prev) MsgVoid(prev, "release");
}

// ============================================================================
// MTLDevice
// ============================================================================
void *DeviceName(void *, void *) {
    // Apple MPS (MPSImageGaussianBlur) parses the "Apple" prefix on device.name
    // to construct its MPSDevice; reporting the raw Vulkan vendor string causes MPSKernel.mm assert.
    return NsString("Apple GPU");
}
void *DeviceFamilyName(void *, void *) { return NsString("Apple"); }
uint64_t DeviceRegistryID(void *self, void *) { return hm_metal_objc_device_registry_id(HandleOf(self)); }
uint64_t DeviceMaxBufferLen(void *self, void *) { return hm_metal_objc_device_max_buffer_length(HandleOf(self)); }
uint64_t DeviceMaxColorAtts(void *self, void *) { return hm_metal_objc_device_max_color_attachments(HandleOf(self)); }
uint64_t DeviceMaxThreadgroupMem(void *self, void *) { return hm_metal_objc_device_max_threadgroup_memory_length(HandleOf(self)); }
MTLSize DeviceMaxThreadsPerTG(void *self, void *) {
    uint64_t w = 256, h = 256, d = 64;
    hm_metal_objc_device_max_threads_per_threadgroup(HandleOf(self), &w, &h, &d);
    return {w, h, d};
}
bool DeviceSupportsFamily(void *self, void *, int64_t fam) {
    // Apple1..3 (1001..1003) + Common1..2 (3001..3002) satisfy MPSDevice without
    // triggering Apple4+ (1004+) tile/heap assertions in QuartzCore.
    if ((fam >= 1001 && fam <= 1003) || (fam >= 3001 && fam <= 3002)) return true;
    if (fam >= 1004 && fam <= 1010) return false;
    return hm_metal_objc_device_supports_family(HandleOf(self), fam);
}
bool DeviceSupportsFeatureSet(void *, void *, uint64_t fs) { return fs <= 15; }

uint64_t ResolveEffectiveSampleCount(uint64_t devHandle, uint64_t requested) {
    const uint64_t c = std::max<uint64_t>(1, requested);
    if (c != 2) return c;
    static std::atomic<int> s_promote2x {-1};
    int mode = s_promote2x.load(std::memory_order_acquire);
    if (mode < 0 && devHandle) {
        const bool has2 = hm_metal_objc_device_supports_sample_count(devHandle, 2);
        const bool has4 = hm_metal_objc_device_supports_sample_count(devHandle, 4);
        mode = (!has2 && has4) ? 1 : 0;
        s_promote2x.store(mode, std::memory_order_release);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "Vulkan MSAA capabilities: 2x=%{public}d 4x=%{public}d promote2xTo4x=%{public}d",
            int(has2), int(has4), mode);
    }
    return mode == 1 ? 4 : c;
}

bool DeviceSupportsTextureSampleCount(void *self, void *, uint64_t c) {
    const uint64_t dev = HandleOf(self);
    if (!dev) return c == 1 || c == 4;
    const uint64_t eff = ResolveEffectiveSampleCount(dev, c);
    return hm_metal_objc_device_supports_sample_count(dev, eff);
}
uint64_t DevicePrivateCount(void *self, void *sel) {
    const char *name = (sel && R().runtime.sel_getName) ? R().runtime.sel_getName(sel) : nullptr;
    return name ? hm_metal_objc_device_private_count(HandleOf(self), name) : 0;
}
uint64_t DeviceReturn64(void *, void *) { return 64; }
uint64_t DeviceReturn256(void *, void *) { return 256; }
uint64_t DeviceReturn16384(void *, void *) { return 16384; }
uint64_t DeviceReturn2048(void *, void *) { return 2048; }
uint64_t DeviceReturn31(void *, void *) { return 31; }
uint64_t DeviceReturn32(void *, void *) { return 32; }
uint64_t DeviceReturn124(void *, void *) { return 124; }
uint64_t DeviceReturn65536(void *, void *) { return 65536; }
uint64_t DeviceReturn2(void *, void *) { return 2; }
uint64_t DeviceMaxTextureWidth2D(void *, void *) { return 16384; }
uint64_t DeviceMaxTextureHeight2D(void *, void *) { return 16384; }
uint64_t DeviceMaxTextureDepth3D(void *, void *) { return 2048; }
uint64_t DeviceRecommendedMaxWorkingSetSize(void *, void *) { return 2ULL * 1024ULL * 1024ULL * 1024ULL; }
uint64_t DeviceCurrentAllocatedSize(void *, void *) { return 0; }
uint64_t DeviceMinLinearTexAlign(void *, void *, uint64_t) { return 64; }
uint64_t DeviceFeatureProfile(void *, void *) { return 0; }
uint64_t DeviceMinBufferNoCopyAlign(void *, void *) { return 4096; }

void *DeviceNewCommandQueue(void *self, void *) {
    return MakeFacade(FacadeKind::Queue, hm_metal_objc_device_new_command_queue(HandleOf(self)), self);
}
void *DeviceNewCommandQueueMax(void *self, void *, uint64_t) { return DeviceNewCommandQueue(self, nullptr); }
void *DeviceNewCommandQueueDesc(void *self, void *, void *) { return DeviceNewCommandQueue(self, nullptr); }

uint32_t PackSwizzle(MTLTextureSwizzleChannels s) {
    return uint32_t(s.red) | (uint32_t(s.green) << 8) | (uint32_t(s.blue) << 16) | (uint32_t(s.alpha) << 24);
}

void ReadTextureDescriptor(void *desc, uint64_t &w, uint64_t &h, uint64_t &d, uint64_t &mips,
    uint64_t &arr, uint64_t &samples, uint64_t &type, uint32_t &usage, uint64_t &fmt,
    uint64_t &storage, uint32_t &swizzle)
{
    w = std::max<uint64_t>(1, Msg<uint64_t>(desc, "width"));
    h = std::max<uint64_t>(1, Msg<uint64_t>(desc, "height"));
    d = std::max<uint64_t>(1, Msg<uint64_t>(desc, "depth"));
    mips = std::max<uint64_t>(1, Msg<uint64_t>(desc, "mipmapLevelCount"));
    arr = std::max<uint64_t>(1, Msg<uint64_t>(desc, "arrayLength"));
    samples = std::max<uint64_t>(1, Msg<uint64_t>(desc, "sampleCount"));
    type = Msg<uint64_t>(desc, "textureType");
    usage = static_cast<uint32_t>(Msg<uint64_t>(desc, "usage"));
    fmt = Msg<uint64_t>(desc, "pixelFormat");
    storage = Msg<uint64_t>(desc, "storageMode");
    swizzle = 0;
    if (Responds(desc, "swizzle")) {
        swizzle = PackSwizzle(Msg<MTLTextureSwizzleChannels>(desc, "swizzle"));
    }
}

struct TextureLayoutInfo {
    uint64_t width = 1;
    uint64_t height = 1;
    uint64_t mipLevels = 1;
    uint64_t arrayLength = 1;
    uint64_t blockW = 1;
    uint64_t blockH = 1;
    uint64_t blockBytes = 4;
    uint64_t sliceBytes = 0;
    uint64_t totalSize = 0;
};

struct MTLTextureLayoutWatermark {
    uint64_t lo;
    uint64_t hi;
};

static std::mutex g_texLayoutMu;
static std::unordered_map<void *, TextureLayoutInfo> g_texLayouts;

static void PixelFormatBlockInfo(uint64_t fmt, uint64_t &bw, uint64_t &bh, uint64_t &bpb) {
    switch (fmt) {
        // ASTC sRGB (186..200), LDR (204..218), HDR (222..236)
        case 186: case 204: case 222: bw = 4; bh = 4; bpb = 16; return;
        case 187: case 205: case 223: bw = 5; bh = 4; bpb = 16; return;
        case 188: case 206: case 224: bw = 5; bh = 5; bpb = 16; return;
        case 189: case 207: case 225: bw = 6; bh = 5; bpb = 16; return;
        case 190: case 208: case 226: bw = 6; bh = 6; bpb = 16; return;
        case 192: case 210: case 228: bw = 8; bh = 5; bpb = 16; return;
        case 193: case 211: case 229: bw = 8; bh = 6; bpb = 16; return;
        case 194: case 212: case 230: bw = 8; bh = 8; bpb = 16; return;
        case 195: case 213: case 231: bw = 10; bh = 5; bpb = 16; return;
        case 196: case 214: case 232: bw = 10; bh = 6; bpb = 16; return;
        case 197: case 215: case 233: bw = 10; bh = 8; bpb = 16; return;
        case 198: case 216: case 234: bw = 10; bh = 10; bpb = 16; return;
        case 199: case 217: case 235: bw = 12; bh = 10; bpb = 16; return;
        case 200: case 218: case 236: bw = 12; bh = 12; bpb = 16; return;
        // PVRTC (Metal requires bytesPerRow=0, bytesPerImage=0; min 2x2 blocks = 32 bytes)
        case 160: case 161: case 164: case 165:
            bw = 8; bh = 4; bpb = 8; return;
        case 162: case 163: case 166: case 167:
            bw = 4; bh = 4; bpb = 8; return;
        // ETC2 / EAC / BC
        case 130: case 131: case 140: case 141: case 142: case 143: case 170: case 171: case 180: case 181:
            bw = 4; bh = 4; bpb = 8; return;
        case 132: case 133: case 134: case 135: case 144: case 145: case 150: case 151: case 152: case 153:
        case 172: case 173: case 174: case 175: case 176: case 177: case 178: case 179: case 182: case 183:
            bw = 4; bh = 4; bpb = 16; return;
        default: break;
    }
    bw = 1;
    bh = 1;
    if (fmt >= 1 && fmt <= 14) bpb = 1;
    else if (fmt >= 20 && fmt <= 43) bpb = 2;
    else if (fmt >= 100 && fmt <= 119) bpb = 8;
    else if (fmt >= 120 && fmt <= 126) bpb = 16;
    else bpb = 4;
}

static bool TexLayoutMipParams(const TextureLayoutInfo &info, uint64_t slice, uint64_t level,
                               uint64_t &outOffset, uint64_t &outRowBytes, uint64_t &outLevelBytes) {
    if (slice >= info.arrayLength || level >= info.mipLevels) return false;
    uint64_t off = slice * info.sliceBytes;
    for (uint64_t l = 0; l <= level; ++l) {
        const uint64_t mw = std::max<uint64_t>(1, info.width >> l);
        const uint64_t mh = std::max<uint64_t>(1, info.height >> l);
        const uint64_t bx = (mw + info.blockW - 1) / info.blockW;
        const uint64_t by = (mh + info.blockH - 1) / info.blockH;
        const uint64_t bpr = bx * info.blockBytes;
        const uint64_t sz = by * bpr;
        if (l == level) {
            outOffset = off;
            outRowBytes = bpr;
            outLevelBytes = sz;
            return true;
        }
        off += sz;
    }
    return false;
}

static uint64_t TexLayoutSize(void *self, void *) {
    std::lock_guard<std::mutex> lock(g_texLayoutMu);
    auto it = g_texLayouts.find(self);
    return it != g_texLayouts.end() ? it->second.totalSize : 0;
}

static uint64_t TexLayoutAlignment(void *, void *) { return 16; }

static MTLTextureLayoutWatermark TexLayoutWatermark(void *, void *) {
    return {0x484d5f4c494e4541ULL, 0x525f4c41594f5554ULL};
}

static void TexLayoutInitialize(void *self, void *, void *mem) {
    if (!mem) return;
    uint64_t sz = 0;
    {
        std::lock_guard<std::mutex> lock(g_texLayoutMu);
        auto it = g_texLayouts.find(self);
        if (it != g_texLayouts.end()) sz = it->second.totalSize;
    }
    if (sz > 0) std::memset(mem, 0, static_cast<size_t>(sz));
}

static void TexLayoutFinalize(void *, void *, void *) {}

static void TexLayoutCopyFromLinear(void *self, void *,
                                    const void *linearBytes, uint64_t linearOffset,
                                    uint64_t linearBpr, uint64_t /*linearBpi*/,
                                    void *textureMemory, uint64_t slice, uint64_t level,
                                    MTLRegion region) {
    if (!linearBytes || !textureMemory || region.size.width == 0 || region.size.height == 0) return;
    TextureLayoutInfo info {};
    {
        std::lock_guard<std::mutex> lock(g_texLayoutMu);
        auto it = g_texLayouts.find(self);
        if (it == g_texLayouts.end()) return;
        info = it->second;
    }
    uint64_t mipOff = 0, dstBpr = 0, mipBytes = 0;
    if (!TexLayoutMipParams(info, slice, level, mipOff, dstBpr, mipBytes)) return;
    const uint64_t rx = region.origin.x / info.blockW;
    const uint64_t ry = region.origin.y / info.blockH;
    const uint64_t cols = (region.size.width + info.blockW - 1) / info.blockW;
    const uint64_t rows = (region.size.height + info.blockH - 1) / info.blockH;
    const uint64_t copyBpr = std::min(cols * info.blockBytes, dstBpr > rx * info.blockBytes ? dstBpr - rx * info.blockBytes : 0);
    const uint64_t srcStride = linearBpr ? linearBpr : copyBpr;
    if (copyBpr == 0) return;
    const auto *srcBase = static_cast<const uint8_t *>(linearBytes) + linearOffset;
    auto *dstBase = static_cast<uint8_t *>(textureMemory) + mipOff;
    for (uint64_t r = 0; r < rows; ++r) {
        const uint64_t dOff = (ry + r) * dstBpr + rx * info.blockBytes;
        if (dOff + copyBpr > mipBytes || mipOff + dOff + copyBpr > info.totalSize) break;
        std::memcpy(dstBase + dOff, srcBase + r * srcStride, static_cast<size_t>(copyBpr));
    }
}

static void TexLayoutCopyFromTexture(void *self, void *,
                                     const void *textureMemory, uint64_t slice, uint64_t level,
                                     MTLRegion region,
                                     void *linearBytes, uint64_t linearOffset,
                                     uint64_t linearBpr, uint64_t /*linearBpi*/) {
    if (!linearBytes || !textureMemory || region.size.width == 0 || region.size.height == 0) return;
    TextureLayoutInfo info {};
    {
        std::lock_guard<std::mutex> lock(g_texLayoutMu);
        auto it = g_texLayouts.find(self);
        if (it == g_texLayouts.end()) return;
        info = it->second;
    }
    uint64_t mipOff = 0, srcBpr = 0, mipBytes = 0;
    if (!TexLayoutMipParams(info, slice, level, mipOff, srcBpr, mipBytes)) return;
    const uint64_t rx = region.origin.x / info.blockW;
    const uint64_t ry = region.origin.y / info.blockH;
    const uint64_t cols = (region.size.width + info.blockW - 1) / info.blockW;
    const uint64_t rows = (region.size.height + info.blockH - 1) / info.blockH;
    const uint64_t copyBpr = std::min(cols * info.blockBytes, srcBpr > rx * info.blockBytes ? srcBpr - rx * info.blockBytes : 0);
    const uint64_t dstStride = linearBpr ? linearBpr : copyBpr;
    if (copyBpr == 0) return;
    const auto *srcBase = static_cast<const uint8_t *>(textureMemory) + mipOff;
    auto *dstBase = static_cast<uint8_t *>(linearBytes) + linearOffset;
    for (uint64_t r = 0; r < rows; ++r) {
        const uint64_t sOff = (ry + r) * srcBpr + rx * info.blockBytes;
        if (sOff + copyBpr > mipBytes || mipOff + sOff + copyBpr > info.totalSize) break;
        std::memcpy(dstBase + r * dstStride, srcBase + sOff, static_cast<size_t>(copyBpr));
    }
}

static void TexLayoutDealloc(void *self, void *) {
    {
        std::lock_guard<std::mutex> lock(g_texLayoutMu);
        g_texLayouts.erase(self);
    }
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}

static void *DeviceNewTextureLayout(void *, void *, void *desc, bool /*isHeapOrBuffer*/) {
    if (!desc) return nullptr;
    void *cls = Cls("HMRealMetalTextureLayout");
    if (!cls) return nullptr;
    uint64_t w, h, d, mips, arr, samples, type, fmt, storage;
    uint32_t usage, swizzle;
    ReadTextureDescriptor(desc, w, h, d, mips, arr, samples, type, usage, fmt, storage, swizzle);
    if (w == 0 || h == 0) return nullptr;
    TextureLayoutInfo info {};
    info.width = w;
    info.height = h;
    info.mipLevels = std::max<uint64_t>(1, mips);
    info.arrayLength = std::max<uint64_t>(1, arr);
    PixelFormatBlockInfo(fmt, info.blockW, info.blockH, info.blockBytes);
    uint64_t sliceSz = 0;
    for (uint64_t l = 0; l < info.mipLevels; ++l) {
        const uint64_t mw = std::max<uint64_t>(1, info.width >> l);
        const uint64_t mh = std::max<uint64_t>(1, info.height >> l);
        const uint64_t bx = (mw + info.blockW - 1) / info.blockW;
        const uint64_t by = (mh + info.blockH - 1) / info.blockH;
        sliceSz += bx * by * info.blockBytes;
    }
    info.sliceBytes = sliceSz;
    info.totalSize = sliceSz * info.arrayLength;
    if (info.totalSize == 0) return nullptr;
    void *obj = Msg<void *>(cls, "alloc");
    if (!obj) return nullptr;
    {
        std::lock_guard<std::mutex> lock(g_texLayoutMu);
        g_texLayouts[obj] = info;
    }
    return obj;
}

static void CacheTexInfoOnHandle(void *texObj, uint64_t w, uint64_t h, uint64_t d,
    uint64_t mips, uint64_t arr, uint64_t samples, uint64_t type, uint64_t fmt,
    uint32_t usage, uint64_t storage)
{
    if (!texObj) return;
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(texObj);
    if (it == R().handles.end()) return;
    auto &e = it->second;
    e.texWidth = w;
    e.texHeight = h;
    e.texDepth = std::max<uint64_t>(1, d);
    e.texMipCount = std::max<uint64_t>(1, mips);
    e.texArrayLen = std::max<uint64_t>(1, arr);
    e.texSampleCount = std::max<uint64_t>(1, samples);
    e.texType = type;
    e.texFormat = fmt;
    e.texUsage = usage;
    e.texStorage = storage;
    e.texResourceOptions = (storage << 4);
    e.texAllowGpuOptimized = true;
    e.texInfoValid = true;
}

void *DeviceNewTexture(void *self, void *, void *desc) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbResTexUs);
    if (!desc) return nullptr;
    uint64_t w, h, d, mips, arr, samples, type, fmt, storage;
    uint32_t usage, swizzle;
    ReadTextureDescriptor(desc, w, h, d, mips, arr, samples, type, usage, fmt, storage, swizzle);
    const uint64_t dev = HandleOf(self);
    const uint64_t effSamples = ResolveEffectiveSampleCount(dev, samples);
    const uint64_t handle = hm_metal_objc_device_new_texture_ex2(
        dev, w, h, d, mips, arr, effSamples, type, usage, fmt, storage, swizzle);
    if (!handle) {
        static std::atomic<uint32_t> s_texFails {0};
        if (s_texFails.fetch_add(1, std::memory_order_relaxed) < 32) {
            const char *err = hm_metal_objc_last_error() ? hm_metal_objc_last_error() : "";
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "DeviceNewTexture FAILED pid=%{public}u %{public}llux%{public}llu samples=%{public}llu(eff=%{public}llu) type=%{public}llu fmt=%{public}llu usage=0x%{public}x storage=%{public}llu err=%{public}s",
                CurrentPid(), (unsigned long long)w, (unsigned long long)h,
                (unsigned long long)samples, (unsigned long long)effSamples,
                (unsigned long long)type, (unsigned long long)fmt,
                usage, (unsigned long long)storage, err);
        }
        return nullptr;
    }
    hm_gpu_texture_register(handle, 0, static_cast<uint32_t>(w), static_cast<uint32_t>(h), fmt);
    void *obj = MakeFacade(FacadeKind::Texture, handle, self);
    CacheTexInfoOnHandle(obj, w, h, d, mips, arr, effSamples, type, fmt, usage, storage);
    return obj;
}

uint32_t GuestIOSurfaceGetID(void *surface) {
    if (!surface) return 0;
    auto *sess = &R();
    auto &c = GetTlsObjcCache(sess);
    if (__builtin_expect(!c.iosurfaceGetIdChecked, 0)) {
        c.iosurfaceGetIdChecked = true;
        if (sess->runtime.dlsym) {
            c.iosurfaceGetId = reinterpret_cast<TlsObjcCache::GetIdFn>(
                sess->runtime.dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "IOSurfaceGetID"));
        }
    }
    if (__builtin_expect(c.iosurfaceGetId != nullptr, 1)) {
        hm::probe::SyncCurrentGuestX18();
        const uint32_t id = c.iosurfaceGetId(surface);
        hm::probe::SyncCurrentGuestX18();
        return id;
    }
    return Responds(surface, "surfaceID") ? Msg<uint32_t>(surface, "surfaceID") : 0;
}

void *DeviceNewTextureWithIOSurface(void *self, void *, void *desc, void *surface, uint64_t plane) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbResIosurfUs);
    if (!desc) return nullptr;
    uint64_t w, h, d, mips, arr, samples, type, fmt, storage;
    uint32_t usage, swizzle;
    ReadTextureDescriptor(desc, w, h, d, mips, arr, samples, type, usage, fmt, storage, swizzle);
    const uint32_t sid = GuestIOSurfaceGetID(surface);
    const uint64_t handle = sid
        ? hm_metal_objc_iosurface_ensure_texture(HandleOf(self), sid, w, h, fmt, usage, storage, CurrentPid())
        : hm_metal_objc_device_new_texture_ex2(HandleOf(self), w, h, d, mips, arr, samples, type, usage, fmt, storage, swizzle);
    if (!handle) {
        static std::atomic<uint32_t> s_iosurfTexFails {0};
        if (s_iosurfTexFails.fetch_add(1, std::memory_order_relaxed) < 16) {
            const char *err = hm_metal_objc_last_error() ? hm_metal_objc_last_error() : "";
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "DeviceNewTextureWithIOSurface FAILED pid=%{public}u sid=%{public}u %{public}llux%{public}llu fmt=%{public}llu usage=0x%{public}x storage=%{public}llu err=%{public}s",
                CurrentPid(), sid, (unsigned long long)w, (unsigned long long)h,
                (unsigned long long)fmt, usage, (unsigned long long)storage, err);
        }
        return nullptr;
    }
    hm_gpu_texture_register(handle, sid, static_cast<uint32_t>(w), static_cast<uint32_t>(h), fmt);
    void *obj = MakeFacade(FacadeKind::Texture, handle, self);
    if (obj) {
        void *retSurf = surface ? Msg<void *>(surface, "retain") : nullptr;
        std::lock_guard<std::mutex> lock(R().handleMutex);
        if (auto it = R().handles.find(obj); it != R().handles.end()) {
            auto &e = it->second;
            e.iosurfaceId = sid;
            e.iosurface = retSurf;
            e.iosurfacePlane = plane;
            e.texWidth = w;
            e.texHeight = h;
            e.texDepth = std::max<uint64_t>(1, d);
            e.texMipCount = std::max<uint64_t>(1, mips);
            e.texArrayLen = std::max<uint64_t>(1, arr);
            e.texSampleCount = std::max<uint64_t>(1, samples);
            e.texType = type;
            e.texFormat = fmt;
            e.texUsage = usage;
            e.texStorage = storage;
            e.texResourceOptions = (storage << 4);
            e.texAllowGpuOptimized = true;
            e.texInfoValid = true;
        }
    }
    return obj;
}

void *DeviceNewTextureWithIOSurfaceSlice(void *self, void *cmd, void *desc, void *surface, uint64_t plane, uint64_t) {
    return DeviceNewTextureWithIOSurface(self, cmd, desc, surface, plane);
}
void *DeviceNewTextureWithIOSurfaceOptions(void *self, void *cmd, void *desc, void *surface, uint64_t plane, uint64_t) {
    return DeviceNewTextureWithIOSurface(self, cmd, desc, surface, plane);
}
void *DeviceNewTextureWithIOSurfaceSliceOptions(void *self, void *cmd, void *desc, void *surface, uint64_t plane, uint64_t, uint64_t) {
    return DeviceNewTextureWithIOSurface(self, cmd, desc, surface, plane);
}

void *DeviceNewBufferLen(void *self, void *, uint64_t len, uint64_t opts) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbResBufUs);
    const uint64_t h = hm_metal_objc_device_new_buffer(HandleOf(self), nullptr, len, opts);
    if (!h) {
        static std::atomic<uint32_t> s_bufFails {0};
        const uint32_t n = s_bufFails.fetch_add(1, std::memory_order_relaxed);
        if (n < 16 || (n % 120) == 0) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "DeviceNewBufferLen FAILED pid=%{public}u len=%{public}llu opts=0x%{public}llx err=%{public}s",
                CurrentPid(), (unsigned long long)len, (unsigned long long)opts, LastRustError().c_str());
        }
    }
    return MakeFacade(FacadeKind::Buffer, h, self);
}
void *DeviceNewBufferBytes(void *self, void *, const void *bytes, uint64_t len, uint64_t opts) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbResBufUs);
    const uint64_t h = hm_metal_objc_device_new_buffer(
        HandleOf(self), reinterpret_cast<const uint8_t *>(bytes), len, opts);
    if (!h) {
        static std::atomic<uint32_t> s_bufBytesFails {0};
        const uint32_t n = s_bufBytesFails.fetch_add(1, std::memory_order_relaxed);
        if (n < 16 || (n % 120) == 0) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "DeviceNewBufferBytes FAILED pid=%{public}u len=%{public}llu opts=0x%{public}llx err=%{public}s",
                CurrentPid(), (unsigned long long)len, (unsigned long long)opts, LastRustError().c_str());
        }
    }
    return MakeFacade(FacadeKind::Buffer, h, self);
}
void *DeviceNewBufferNoCopy(void *self, void *, void *bytes, uint64_t len, uint64_t opts, void *) {
    void *obj = DeviceNewBufferBytes(self, nullptr, bytes, len, opts);
    if (obj && bytes && len > 0) {
        const uint64_t bufH = HandleOf(obj);
        void *dstPtr = bufH ? hm_metal_objc_buffer_contents(bufH) : nullptr;
        const uint64_t dstLen = bufH ? hm_metal_objc_buffer_length(bufH) : 0;
        const uint64_t initHash = HashNoCopyBytes(
            reinterpret_cast<const uint8_t *>(bytes), static_cast<size_t>(len));
        std::lock_guard<std::mutex> lock(R().handleMutex);
        if (auto it = R().handles.find(obj); it != R().handles.end()) {
            it->second.noCopyPtr = bytes;
            it->second.noCopyLen = len;
            it->second.noCopyBufHandle = it->second.handle;
            it->second.noCopyCopyOffset = 0;
            it->second.noCopyCopyLen = len;
            it->second.noCopyDstPtr = dstPtr;
            it->second.noCopyDstLen = dstLen;
            it->second.noCopyLastHash = initHash;
            it->second.noCopySyncedOnce = true;
            it->second.noCopyDirty = false;
        }
        // Refresh TLS FastSlot hasNoCopy flag for the newly created buffer.
        auto &slot = t_fastCache[FastCacheSlot(obj)];
        if (slot.obj == obj) slot.hasNoCopy = true;
    }
    return obj;
}

void *LoadLibraryFromNSData(void *self, void *data, void **errorOut) {
    if (!data) return nullptr;
    const uint8_t *bytes = Msg<const uint8_t *>(data, "bytes");
    const uint64_t len = Msg<uint64_t>(data, "length");
    if (!bytes || !len) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "LoadLibraryFromNSData empty bytes=%{public}p len=%{public}llu pid=%{public}u",
            bytes, (unsigned long long)len, CurrentPid());
        return nullptr;
    }
    const uint64_t h = hm_metal_objc_device_new_library_with_data(HandleOf(self), bytes, static_cast<size_t>(len));
    if (!h) {
        const std::string err = LastRustError();
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
            "DeviceNewLibraryWithData FAILED pid=%{public}u len=%{public}llu err=%{public}s",
            CurrentPid(), (unsigned long long)len, err.c_str());
        if (errorOut) *errorOut = MakeNSError(err);
        return nullptr;
    }
    return MakeFacade(FacadeKind::Library, h, self);
}

void *DeviceNewLibraryWithData(void *self, void *, void *dispatchData, void **errorOut) {
    // dispatch_data_t is toll-free bridged to NSData on Darwin.
    return LoadLibraryFromNSData(self, dispatchData, errorOut);
}

static bool IsIconServicesAgentProcess() {
    const auto *guest = hm::probe::CurrentSession().g_activeGuest;
    if (!guest || !guest->executable) return false;
    return std::strstr(guest->executable, "iconservicesagent") != nullptr;
}

static bool AllowCoreImageGpuLibrary() {
    // Never risk breaking iconservicesagent or fullSimulatorProcess CPU fallback.
    if (hm::probe::CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) ||
        IsIconServicesAgentProcess()) {
        return false;
    }
    const char *optIn = std::getenv("HM_COREIMAGE_GPU");
    return optIn && optIn[0] == '1';
}

void *DeviceNewLibraryWithURL(void *self, void *, void *url, void **errorOut) {
    if (!url) return nullptr;
    void *pathNs = Msg<void *>(url, "path");
    const std::string path = FromNsString(pathNs);
    // CoreImage's `ci_*.metallib` (MTLLibraryTypeCoreImage) expects Apple's private
    // `_MTLLibrary` C++ internals and faults at +0x28 inside CoreImage when handed a
    // facade library, killing `iconservicesagent` workers and blocking SpringBoard/Settings.
    // Returning NSError lets CoreImage cleanly fall back to its CPU kernel path unless
    // standalone opt-in GPU CoreImage (`HM_COREIMAGE_GPU=1`) is explicitly enabled.
    if (path.find("CoreImage.framework/") != std::string::npos) {
        if (!AllowCoreImageGpuLibrary()) {
            if (errorOut) *errorOut = MakeNSError("CoreImage Metal library uses CPU fallback");
            return nullptr;
        }
        static std::atomic<bool> s_ciGpuLogged {false};
        if (!s_ciGpuLogged.exchange(true, std::memory_order_relaxed)) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
                "[TUNE] coreimage_gpu_optin=1 allowing CoreImage metallib path=%{public}s pid=%{public}u",
                path.c_str(), CurrentPid());
        }
    }
    void *nsDataCls = Cls("NSData");
    void *data = nsDataCls ? Msg<void *>(nsDataCls, "dataWithContentsOfURL:options:error:", url, 0ULL, errorOut) : nullptr;
    if (!data && nsDataCls && pathNs) {
        data = Msg<void *>(nsDataCls, "dataWithContentsOfFile:", pathNs);
    }
    if (!data) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
            "DeviceNewLibraryURL failed to read path=%{public}s pid=%{public}u", path.c_str(), CurrentPid());
        return nullptr;
    }
    void *lib = LoadLibraryFromNSData(self, data, errorOut);
    if (lib) {
        if (path.find("QuartzCore.framework/default.metallib") != std::string::npos) {
            g_backboardPid.store(CurrentPid(), std::memory_order_relaxed);
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "DeviceNewLibraryURL loaded path=%{public}s handle=%{public}llu",
            path.c_str(), (unsigned long long)HandleOf(lib));
    } else {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
            "DeviceNewLibraryURL parse failed path=%{public}s err=%{public}s",
            path.c_str(), LastRustError().c_str());
    }
    return lib;
}

void *DeviceNewLibraryWithURLOpts(void *self, void *, void *url, void *, void **errorOut) {
    return DeviceNewLibraryWithURL(self, nullptr, url, errorOut);
}

void *DeviceNewLibraryWithFile(void *self, void *, void *path, void **errorOut) {
    if (!path) return nullptr;
    void *urlCls = Cls("NSURL");
    void *url = urlCls ? Msg<void *>(urlCls, "fileURLWithPath:", path) : nullptr;
    return DeviceNewLibraryWithURL(self, nullptr, url, errorOut);
}

void *DeviceNewLibraryWithFileOpts(void *self, void *, void *path, void *, void **errorOut) {
    return DeviceNewLibraryWithFile(self, nullptr, path, errorOut);
}

void *DeviceNewDefaultLibraryBundle(void *self, void *, void *bundle, void **errorOut) {
    if (!bundle) {
        void *bCls = Cls("NSBundle");
        bundle = bCls ? Msg<void *>(bCls, "mainBundle") : nullptr;
    }
    if (!bundle) return nullptr;
    void *url = Msg<void *>(bundle, "URLForResource:withExtension:", NsString("default"), NsString("metallib"));
    if (!url) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "DeviceNewDefaultLibraryBundle: no default.metallib in bundle pid=%{public}u", CurrentPid());
        return nullptr;
    }
    return DeviceNewLibraryWithURL(self, nullptr, url, errorOut);
}
void *DeviceNewDefaultLibrary(void *self, void *) { return DeviceNewDefaultLibraryBundle(self, nullptr, nullptr, nullptr); }

void *DeviceNewLibraryWithSource(void *self, void *, void *source, void *, void **errorOut) {
    const std::string src = FromNsString(source);
    if (src.empty()) return nullptr;
    const uint64_t h = hm_metal_objc_device_new_library_with_source(
        HandleOf(self), reinterpret_cast<const uint8_t *>(src.data()), src.size());
    if (!h) {
        const std::string err = LastRustError();
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
            "DeviceNewLibraryWithSource FAILED pid=%{public}u len=%{public}zu err=%{public}s",
            CurrentPid(), src.size(), err.c_str());
        if (errorOut) *errorOut = MakeNSError(err);
        return nullptr;
    }
    return MakeFacade(FacadeKind::Library, h, self);
}

void *DeviceNewSampler(void *self, void *, void *desc) {
    HmMetalSamplerInfo info {};
    if (desc) {
        info.min_filter = Msg<uint64_t>(desc, "minFilter");
        info.mag_filter = Msg<uint64_t>(desc, "magFilter");
        info.mip_filter = Msg<uint64_t>(desc, "mipFilter");
        info.s_address_mode = Msg<uint64_t>(desc, "sAddressMode");
        info.t_address_mode = Msg<uint64_t>(desc, "tAddressMode");
        info.r_address_mode = Msg<uint64_t>(desc, "rAddressMode");
        info.border_color = Msg<uint64_t>(desc, "borderColor");
        info.normalized_coordinates = Msg<bool>(desc, "normalizedCoordinates") ? 1 : 0;
        info.max_anisotropy = std::max<uint64_t>(1, Msg<uint64_t>(desc, "maxAnisotropy"));
        info.compare_function = Msg<uint64_t>(desc, "compareFunction");
        if (Responds(desc, "reductionMode")) {
            info.reduction_mode = Msg<uint64_t>(desc, "reductionMode");
        }
        if (Responds(desc, "supportArgumentBuffers")) {
            info.support_argument_buffers = Msg<bool>(desc, "supportArgumentBuffers") ? 1 : 0;
        }
        if (Responds(desc, "lodAverage")) {
            info.lod_average = Msg<bool>(desc, "lodAverage") ? 1 : 0;
        }
        info.lod_min_clamp = Msg<float>(desc, "lodMinClamp");
        info.lod_max_clamp = Msg<float>(desc, "lodMaxClamp");
        if (!std::isfinite(info.lod_min_clamp) || info.lod_min_clamp < 0.0f) {
            info.lod_min_clamp = 0.0f;
        }
        if (!std::isfinite(info.lod_max_clamp) || info.lod_max_clamp < info.lod_min_clamp) {
            info.lod_max_clamp = 3.402823466e+38f;
        }
    } else {
        info.normalized_coordinates = 1;
        info.max_anisotropy = 1;
        info.lod_max_clamp = 3.402823466e+38f;
    }
    uint64_t h = hm_metal_objc_device_new_sampler(HandleOf(self), &info);
    if (!h) {
        const std::string firstErr = LastRustError();
        HmMetalSamplerInfo fallback {};
        fallback.min_filter = 1; // Linear
        fallback.mag_filter = 1; // Linear
        fallback.mip_filter = 0; // NotMipmapped
        fallback.s_address_mode = 0; // ClampToEdge
        fallback.t_address_mode = 0;
        fallback.r_address_mode = 0;
        fallback.normalized_coordinates = 1;
        fallback.max_anisotropy = 1;
        fallback.lod_min_clamp = 0.0f;
        fallback.lod_max_clamp = 3.402823466e+38f;
        h = hm_metal_objc_device_new_sampler(HandleOf(self), &fallback);
        static std::atomic<uint32_t> s_samplerFails {0};
        const uint32_t n = s_samplerFails.fetch_add(1, std::memory_order_relaxed);
        if (n < 16 || (n % 120) == 0) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "DeviceNewSampler FAILED pid=%{public}u min=%{public}llu mag=%{public}llu mip=%{public}llu addr=(%{public}llu,%{public}llu,%{public}llu) aniso=%{public}llu cmp=%{public}llu red=%{public}llu fallbackOk=%{public}d err=%{public}s",
                CurrentPid(), (unsigned long long)info.min_filter, (unsigned long long)info.mag_filter,
                (unsigned long long)info.mip_filter, (unsigned long long)info.s_address_mode,
                (unsigned long long)info.t_address_mode, (unsigned long long)info.r_address_mode,
                (unsigned long long)info.max_anisotropy, (unsigned long long)info.compare_function,
                (unsigned long long)info.reduction_mode, h != 0 ? 1 : 0, firstErr.c_str());
        }
    }
    return MakeFacade(FacadeKind::Sampler, h, self);
}

void *DeviceNewDepthStencil(void *self, void *, void *desc) {
    HmMetalDepthStencilInfo info {};
    auto readStencil = [](void *s, HmMetalStencilInfo &out) {
        if (!s) return false;
        out.compare_function = Msg<uint64_t>(s, "stencilCompareFunction");
        out.stencil_failure_operation = Msg<uint64_t>(s, "stencilFailureOperation");
        out.depth_failure_operation = Msg<uint64_t>(s, "depthFailureOperation");
        out.depth_stencil_pass_operation = Msg<uint64_t>(s, "depthStencilPassOperation");
        out.read_mask = Msg<uint32_t>(s, "readMask");
        out.write_mask = Msg<uint32_t>(s, "writeMask");
        return true;
    };
    if (desc) {
        info.depth_compare_function = Msg<uint64_t>(desc, "depthCompareFunction");
        info.depth_write_enabled = Msg<bool>(desc, "isDepthWriteEnabled") ? 1 : 0;
        info.has_front_stencil = readStencil(Msg<void *>(desc, "frontFaceStencil"), info.front_stencil) ? 1 : 0;
        info.has_back_stencil = readStencil(Msg<void *>(desc, "backFaceStencil"), info.back_stencil) ? 1 : 0;
    }
    const uint64_t dsHandle = hm_metal_objc_device_new_depth_stencil_state(HandleOf(self), &info);
    if (!dsHandle) {
        static std::atomic<uint32_t> s_dsFails {0};
        const uint32_t n = s_dsFails.fetch_add(1, std::memory_order_relaxed);
        if (n < 16 || (n % 120) == 0) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "DeviceNewDepthStencil FAILED pid=%{public}u cmp=%{public}llu write=%{public}llu err=%{public}s",
                CurrentPid(), (unsigned long long)info.depth_compare_function,
                (unsigned long long)info.depth_write_enabled, LastRustError().c_str());
        }
    }
    void *obj = MakeFacade(FacadeKind::DepthStencil, dsHandle, self);
    if (obj) {
        auto stencilReads = [](uint64_t has, const HmMetalStencilInfo &s) {
            if (!has) return false;
            // MTLCompareFunctionAlways == 7, MTLCompareFunctionNever == 0.
            if (s.compare_function != 7 && s.compare_function != 0) return true;
            // Keep(0), Zero(1), Replace(2) do not read existing stencil value;
            // Increment/Decrement/Invert(3..7) read-modify-write stencil.
            return (s.stencil_failure_operation >= 3) ||
                   (s.depth_failure_operation >= 3) ||
                   (s.depth_stencil_pass_operation >= 3);
        };
        auto stencilWrites = [](uint64_t has, const HmMetalStencilInfo &s) {
            if (!has || s.write_mask == 0) return false;
            return (s.stencil_failure_operation != 0) ||
                   (s.depth_failure_operation != 0) ||
                   (s.depth_stencil_pass_operation != 0);
        };
        const bool rDepth = (info.depth_compare_function != 7 && info.depth_compare_function != 0);
        const bool wDepth = (info.depth_write_enabled != 0);
        const bool rStencil = stencilReads(info.has_front_stencil, info.front_stencil) ||
                              stencilReads(info.has_back_stencil, info.back_stencil);
        const bool wStencil = stencilWrites(info.has_front_stencil, info.front_stencil) ||
                              stencilWrites(info.has_back_stencil, info.back_stencil);
        std::lock_guard<std::mutex> lock(R().handleMutex);
        if (auto it = R().handles.find(obj); it != R().handles.end()) {
            it->second.dsReadsDepth = rDepth;
            it->second.dsWritesDepth = wDepth;
            it->second.dsReadsStencil = rStencil;
            it->second.dsWritesStencil = wStencil;
        }
    }
    return obj;
}

bool DSReadsDepth(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() && it->second.dsReadsDepth;
}
bool DSWritesDepth(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() && it->second.dsWritesDepth;
}
bool DSReadsStencil(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() && it->second.dsReadsStencil;
}
bool DSWritesStencil(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() && it->second.dsWritesStencil;
}

void *DeviceNewRenderPipeline(void *self, void *, void *desc, void **errorOut) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbResPipeUs);
    if (!desc) return nullptr;
    void *vFn = Msg<void *>(desc, "vertexFunction");
    void *fFn = Msg<void *>(desc, "fragmentFunction");
    const uint64_t vh = HandleOf(vFn);
    const uint64_t fh = HandleOf(fFn);
    if (!vh) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "DeviceNewRenderPipeline missing vertexFunction pid=%{public}u", CurrentPid());
        if (errorOut) *errorOut = MakeNSError("render pipeline missing vertexFunction");
        return nullptr;
    }
    HmMetalColorAttachmentInfo att[8] {};
    if (void *atts = Msg<void *>(desc, "colorAttachments")) {
        const bool canPeek = Msg<bool>(atts, "respondsToSelector:", Sel("_descriptorAtIndex:"));
        const char *atIdxSel = canPeek ? "_descriptorAtIndex:" : "objectAtIndexedSubscript:";
        for (uint64_t i = 0; i < 8; ++i) {
            void *c = Msg<void *>(atts, atIdxSel, i);
            if (!c) continue;
            const uint64_t pf = Msg<uint64_t>(c, "pixelFormat");
            if (!pf) continue;
            att[i].pixel_format = pf;
            att[i].blending_enabled = Msg<bool>(c, "isBlendingEnabled") ? 1 : 0;
            att[i].source_rgb_blend_factor = Msg<uint64_t>(c, "sourceRGBBlendFactor");
            att[i].destination_rgb_blend_factor = Msg<uint64_t>(c, "destinationRGBBlendFactor");
            att[i].rgb_blend_operation = Msg<uint64_t>(c, "rgbBlendOperation");
            att[i].source_alpha_blend_factor = Msg<uint64_t>(c, "sourceAlphaBlendFactor");
            att[i].destination_alpha_blend_factor = Msg<uint64_t>(c, "destinationAlphaBlendFactor");
            att[i].alpha_blend_operation = Msg<uint64_t>(c, "alphaBlendOperation");
            att[i].write_mask = Msg<uint64_t>(c, "writeMask");
        }
    }
    std::vector<HmMetalVertexAttributeInfo> attrs;
    std::vector<HmMetalVertexLayoutInfo> layouts;
    if (void *vd = Msg<void *>(desc, "vertexDescriptor")) {
        if (void *aArr = Msg<void *>(vd, "attributes")) {
            const char *aSel = Responds(aArr, "_descriptorAtIndex:")
                ? "_descriptorAtIndex:" : "objectAtIndexedSubscript:";
            for (uint64_t i = 0; i < 31; ++i) {
                void *a = Msg<void *>(aArr, aSel, i);
                if (!a) continue;
                const uint64_t fmt = Msg<uint64_t>(a, "format");
                if (fmt != 0) {
                    attrs.push_back({i, fmt, Msg<uint64_t>(a, "offset"), Msg<uint64_t>(a, "bufferIndex")});
                }
            }
        }
        if (void *lArr = Msg<void *>(vd, "layouts")) {
            const char *lSel = Responds(lArr, "_descriptorAtIndex:")
                ? "_descriptorAtIndex:" : "objectAtIndexedSubscript:";
            for (uint64_t i = 0; i < 31; ++i) {
                void *l = Msg<void *>(lArr, lSel, i);
                if (!l) continue;
                const uint64_t stride = Msg<uint64_t>(l, "stride");
                if (stride != 0) {
                    layouts.push_back({i, stride, Msg<uint64_t>(l, "stepFunction"), Msg<uint64_t>(l, "stepRate")});
                }
            }
        }
    }
    if (CurrentPid() > 50) {
        static std::atomic<uint32_t> s_appPipeLogs {0};
        if (s_appPipeLogs.fetch_add(1, std::memory_order_relaxed) < 12) {
            std::string bufIdxList;
            for (const auto &a : attrs) {
                if (!bufIdxList.empty()) bufIdxList += ",";
                bufIdxList += std::to_string(a.index) + "@" + std::to_string(a.buffer_index) + ":" + std::to_string(a.format);
            }
            std::string layList;
            for (const auto &l : layouts) {
                if (!layList.empty()) layList += ",";
                layList += std::to_string(l.buffer_index) + ":" + std::to_string(l.stride);
            }
            std::string vdDesc;
            void *aArrPtr = nullptr;
            void *a0Ptr = nullptr;
            uint64_t a0Fmt = 0, a0Off = 0, a0Buf = 0;
            if (void *vd = Msg<void *>(desc, "vertexDescriptor")) {
                aArrPtr = Msg<void *>(vd, "attributes");
                if (aArrPtr) {
                    a0Ptr = Msg<void *>(aArrPtr, "objectAtIndexedSubscript:", static_cast<uint64_t>(0));
                    if (a0Ptr) {
                        a0Fmt = Msg<uint64_t>(a0Ptr, "format");
                        a0Off = Msg<uint64_t>(a0Ptr, "offset");
                        a0Buf = Msg<uint64_t>(a0Ptr, "bufferIndex");
                    }
                }
                vdDesc = FromNsString(Msg<void *>(vd, "description"));
                for (char &ch : vdDesc) {
                    if (ch == '\n' || ch == '\r' || ch == '\t') ch = ' ';
                }
                if (vdDesc.size() > 450) vdDesc.resize(450);
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
                "AppPipeline pid=%{public}u attrs=%{public}zu [%{public}s] layouts=%{public}zu [%{public}s] aArr=%{public}p a0=%{public}p(%{public}llu/%{public}llu/%{public}llu) vd=%{public}s",
                CurrentPid(), attrs.size(), bufIdxList.c_str(), layouts.size(), layList.c_str(),
                aArrPtr, a0Ptr, (unsigned long long)a0Fmt, (unsigned long long)a0Off, (unsigned long long)a0Buf,
                vdDesc.c_str());
        }
    }
    const uint64_t depthFmt = Msg<uint64_t>(desc, "depthAttachmentPixelFormat");
    const uint64_t stencilFmt = Msg<uint64_t>(desc, "stencilAttachmentPixelFormat");
    uint64_t reqSamples = Msg<uint64_t>(desc, "rasterSampleCount");
    if (reqSamples == 0 && Msg<bool>(desc, "respondsToSelector:", Sel("sampleCount"))) {
        reqSamples = Msg<uint64_t>(desc, "sampleCount");
    }
    const uint64_t samples = ResolveEffectiveSampleCount(
        HandleOf(self), std::max<uint64_t>(1, reqSamples));
    uint64_t h = 0;
    {
        ScopedGuestWaitRelease releaseGate(IsBackboardProcess());
        h = hm_metal_objc_device_new_render_pipeline_ex(
            HandleOf(self), vh, fh, att,
            attrs.data(), attrs.size(), layouts.data(), layouts.size(),
            depthFmt, stencilFmt, samples);
    }
    if (!h) {
        const std::string err = LastRustError();
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
            "DeviceNewRenderPipeline FAILED pid=%{public}u colorFmt=%{public}llu err=%{public}s",
            CurrentPid(), (unsigned long long)att[0].pixel_format, err.c_str());
        if (errorOut) *errorOut = MakeNSError(err);
        return nullptr;
    }
    return MakeFacade(FacadeKind::Pipeline, h, self);
}

// ---- MTLRenderPipelineReflection / MTLArgument / MTLStructType / MTLStructMember / MTLArrayType ----
struct ReflArgData {
    std::string name;
    uint64_t bindingType = 0;
    uint64_t access = 0;
    uint64_t index = 0;
    bool isUsed = false;
    bool isArgument = false;
    bool isDepthTexture = false;
    uint64_t bufferAlignment = 0;
    uint64_t bufferDataSize = 0;
    uint64_t bufferDataType = 0;
    uint64_t textureType = 0;
    uint64_t textureDataType = 0;
    uint64_t arrayLength = 1;
    uint64_t tgAlignment = 0;
    uint64_t tgDataSize = 0;
    void *structTypeObj = nullptr;
};
struct ReflMemberData {
    std::string name;
    uint64_t offset = 0;
    uint64_t dataType = 0;
    uint64_t argumentIndex = 0;
    void *structTypeObj = nullptr;
    void *arrayTypeObj = nullptr;
};
struct ReflStructData {
    void *membersArray = nullptr;
    std::vector<std::pair<std::string, void *>> byName;
};
struct ReflArrayData {
    uint64_t elementType = 0;
    uint64_t arrayLength = 0;
    uint64_t stride = 0;
    void *elemStructObj = nullptr;
    void *elemArrayObj = nullptr;
};
struct ReflPipeData {
    void *vertexArgs = nullptr;
    void *fragmentArgs = nullptr;
    void *tileArgs = nullptr;
};

static std::mutex g_reflMutex;
static std::unordered_map<void *, ReflPipeData> g_reflPipes;
static std::unordered_map<void *, ReflArgData> g_reflArgs;
static std::unordered_map<void *, ReflStructData> g_reflStructs;
static std::unordered_map<void *, ReflMemberData> g_reflMembers;
static std::unordered_map<void *, ReflArrayData> g_reflArrays;

static void *BuildReflArrayObj(uint64_t arrHandle);
static void *BuildReflStructObj(uint64_t stHandle);

static void *MakeNsArray(const std::vector<void *> &items) {
    void *cls = Cls("NSArray");
    if (!cls) return nullptr;
    if (items.empty()) return Msg<void *>(cls, "array");
    return Msg<void *>(cls, "arrayWithObjects:count:", items.data(), static_cast<uint64_t>(items.size()));
}

static void *BuildReflArrayObj(uint64_t arrHandle) {
    if (!arrHandle) return nullptr;
    HmMetalArrayTypeInfo info {};
    const uint64_t ok = hm_metal_objc_array_type_info(arrHandle, &info);
    hm_metal_objc_array_type_release(arrHandle);
    if (!ok) return nullptr;
    void *cls = Cls("HMRealMetalArrayType");
    if (!cls) return nullptr;
    void *obj = Msg<void *>(cls, "alloc");
    if (!obj) return nullptr;
    ReflArrayData data {};
    data.elementType = info.element_type;
    data.arrayLength = info.array_length;
    data.stride = info.stride;
    data.elemStructObj = BuildReflStructObj(info.elem_struct_handle);
    data.elemArrayObj = BuildReflArrayObj(info.elem_array_handle);
    if (data.elemStructObj) Msg<void *>(data.elemStructObj, "retain");
    if (data.elemArrayObj) Msg<void *>(data.elemArrayObj, "retain");
    std::lock_guard<std::mutex> lock(g_reflMutex);
    g_reflArrays[obj] = data;
    return obj;
}

static void *BuildReflStructObj(uint64_t stHandle) {
    if (!stHandle) return nullptr;
    const uint64_t count = hm_metal_objc_struct_member_count(stHandle);
    void *mCls = Cls("HMRealMetalStructMember");
    void *sCls = Cls("HMRealMetalStructType");
    if (!mCls || !sCls) {
        hm_metal_objc_struct_type_release(stHandle);
        return nullptr;
    }
    std::vector<void *> memberObjs;
    std::vector<std::pair<std::string, void *>> byName;
    memberObjs.reserve(count);
    for (uint64_t i = 0; i < count; ++i) {
        HmMetalStructMemberInfo mi {};
        if (!hm_metal_objc_struct_member_info(stHandle, i, &mi)) continue;
        void *mObj = Msg<void *>(mCls, "alloc");
        if (!mObj) continue;
        ReflMemberData md {};
        if (mi.name_ptr && mi.name_len) md.name.assign(reinterpret_cast<const char *>(mi.name_ptr), mi.name_len);
        md.offset = mi.offset;
        md.dataType = mi.data_type;
        md.argumentIndex = mi.argument_index;
        md.structTypeObj = BuildReflStructObj(mi.struct_handle);
        md.arrayTypeObj = BuildReflArrayObj(mi.array_handle);
        if (md.structTypeObj) Msg<void *>(md.structTypeObj, "retain");
        if (md.arrayTypeObj) Msg<void *>(md.arrayTypeObj, "retain");
        {
            std::lock_guard<std::mutex> lock(g_reflMutex);
            g_reflMembers[mObj] = md;
        }
        byName.emplace_back(md.name, mObj);
        memberObjs.push_back(mObj);
    }
    hm_metal_objc_struct_type_release(stHandle);
    void *sObj = Msg<void *>(sCls, "alloc");
    if (!sObj) return nullptr;
    void *arr = MakeNsArray(memberObjs);
    if (arr) Msg<void *>(arr, "retain");
    for (void *mObj : memberObjs) (void)Msg<void *>(mObj, "release");
    std::lock_guard<std::mutex> lock(g_reflMutex);
    g_reflStructs[sObj] = ReflStructData { arr, std::move(byName) };
    return sObj;
}

static void *BuildReflStageArray(uint64_t reflHandle, uint32_t stage) {
    const uint64_t count = hm_metal_objc_reflection_binding_count(reflHandle, stage);
    void *aCls = Cls("HMRealMetalArgument");
    std::vector<void *> argObjs;
    if (aCls) {
        argObjs.reserve(count);
        for (uint64_t i = 0; i < count; ++i) {
            HmMetalBindingInfo bi {};
            if (!hm_metal_objc_reflection_binding_info(reflHandle, stage, i, &bi)) continue;
            void *aObj = Msg<void *>(aCls, "alloc");
            if (!aObj) continue;
            ReflArgData ad {};
            if (bi.name_ptr && bi.name_len) ad.name.assign(reinterpret_cast<const char *>(bi.name_ptr), bi.name_len);
            ad.bindingType = bi.binding_type;
            ad.access = bi.access;
            ad.index = bi.index;
            ad.isUsed = bi.is_used != 0;
            ad.isArgument = bi.is_argument != 0;
            ad.isDepthTexture = bi.is_depth_texture != 0;
            ad.bufferAlignment = bi.buffer_alignment;
            ad.bufferDataSize = bi.buffer_data_size;
            ad.bufferDataType = bi.buffer_data_type;
            ad.textureType = bi.texture_type;
            ad.textureDataType = bi.texture_data_type;
            ad.arrayLength = bi.array_length ? bi.array_length : 1;
            ad.tgAlignment = bi.tg_alignment;
            ad.tgDataSize = bi.tg_data_size;
            ad.structTypeObj = BuildReflStructObj(bi.struct_handle);
            if (ad.structTypeObj) Msg<void *>(ad.structTypeObj, "retain");
            {
                std::lock_guard<std::mutex> lock(g_reflMutex);
                g_reflArgs[aObj] = std::move(ad);
            }
            argObjs.push_back(aObj);
        }
    }
    void *arr = MakeNsArray(argObjs);
    if (arr) Msg<void *>(arr, "retain");
    for (void *aObj : argObjs) (void)Msg<void *>(aObj, "release");
    return arr;
}

static void *BuildRenderPipelineReflectionObj(uint64_t pipeHandle) {
    if (!pipeHandle) return nullptr;
    const uint64_t reflH = hm_metal_objc_render_pipeline_compiled_reflection(pipeHandle);
    if (!reflH) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "compiled_reflection FAILED pid=%{public}u err=%{public}s",
            CurrentPid(), LastRustError().c_str());
        return nullptr;
    }
    void *rCls = Cls("HMRealMetalRenderPipelineReflection");
    if (!rCls) {
        hm_metal_objc_reflection_release(reflH);
        return nullptr;
    }
    void *obj = Msg<void *>(rCls, "alloc");
    if (!obj) {
        hm_metal_objc_reflection_release(reflH);
        return nullptr;
    }
    ReflPipeData pd {};
    pd.vertexArgs = BuildReflStageArray(reflH, 0);
    pd.fragmentArgs = BuildReflStageArray(reflH, 1);
    pd.tileArgs = BuildReflStageArray(reflH, 2);
    hm_metal_objc_reflection_release(reflH);
    {
        std::lock_guard<std::mutex> lock(g_reflMutex);
        g_reflPipes[obj] = pd;
    }
    return obj;
}

void *ReflPipeVertexArgs(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflPipes.find(self); return it != g_reflPipes.end() ? it->second.vertexArgs : MakeNsArray({}); }
void *ReflPipeFragmentArgs(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflPipes.find(self); return it != g_reflPipes.end() ? it->second.fragmentArgs : MakeNsArray({}); }
void *ReflPipeTileArgs(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflPipes.find(self); return it != g_reflPipes.end() ? it->second.tileArgs : MakeNsArray({}); }
void ReflPipeDealloc(void *self, void *) {
    ReflPipeData pd {};
    { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflPipes.find(self); if (it != g_reflPipes.end()) { pd = it->second; g_reflPipes.erase(it); } }
    if (pd.vertexArgs) (void)Msg<void *>(pd.vertexArgs, "release");
    if (pd.fragmentArgs) (void)Msg<void *>(pd.fragmentArgs, "release");
    if (pd.tileArgs) (void)Msg<void *>(pd.tileArgs, "release");
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}
void *ReflArgName(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return NsString(it != g_reflArgs.end() ? it->second.name.c_str() : ""); }
uint64_t ReflArgType(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.bindingType : 0; }
uint64_t ReflArgAccess(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.access : 0; }
uint64_t ReflArgIndex(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.index : 0; }
bool ReflArgActive(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() && it->second.isUsed; }
bool ReflArgIsArg(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() && it->second.isArgument; }
uint64_t ReflArgBufAlign(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.bufferAlignment : 0; }
uint64_t ReflArgBufSize(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.bufferDataSize : 0; }
uint64_t ReflArgBufType(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.bufferDataType : 0; }
void *ReflArgBufStruct(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.structTypeObj : nullptr; }
uint64_t ReflArgTexType(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.textureType : 0; }
uint64_t ReflArgTexDataType(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.textureDataType : 0; }
bool ReflArgIsDepthTex(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() && it->second.isDepthTexture; }
uint64_t ReflArgArrayLen(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.arrayLength : 1; }
uint64_t ReflArgTgAlign(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.tgAlignment : 0; }
uint64_t ReflArgTgSize(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); return it != g_reflArgs.end() ? it->second.tgDataSize : 0; }
void ReflArgDealloc(void *self, void *) {
    void *stObj = nullptr;
    { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArgs.find(self); if (it != g_reflArgs.end()) { stObj = it->second.structTypeObj; g_reflArgs.erase(it); } }
    if (stObj) (void)Msg<void *>(stObj, "release");
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}
void *ReflStructMembers(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflStructs.find(self); return it != g_reflStructs.end() ? it->second.membersArray : MakeNsArray({}); }
void *ReflStructMemberByName(void *self, void *, void *nameNs) {
    const std::string name = FromNsString(nameNs);
    std::lock_guard<std::mutex> l(g_reflMutex);
    auto it = g_reflStructs.find(self);
    if (it == g_reflStructs.end()) return nullptr;
    for (const auto &kv : it->second.byName) if (kv.first == name) return kv.second;
    return nullptr;
}
uint64_t ReflStructDataType(void *, void *) { return 1; } // MTLDataTypeStruct
void ReflStructDealloc(void *self, void *) {
    void *arr = nullptr;
    { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflStructs.find(self); if (it != g_reflStructs.end()) { arr = it->second.membersArray; g_reflStructs.erase(it); } }
    if (arr) (void)Msg<void *>(arr, "release");
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}
void *ReflMemberName(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflMembers.find(self); return NsString(it != g_reflMembers.end() ? it->second.name.c_str() : ""); }
uint64_t ReflMemberOffset(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflMembers.find(self); return it != g_reflMembers.end() ? it->second.offset : 0; }
uint64_t ReflMemberDataType(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflMembers.find(self); return it != g_reflMembers.end() ? it->second.dataType : 0; }
uint64_t ReflMemberArgIdx(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflMembers.find(self); return it != g_reflMembers.end() ? it->second.argumentIndex : 0; }
void *ReflMemberStruct(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflMembers.find(self); return it != g_reflMembers.end() ? it->second.structTypeObj : nullptr; }
void *ReflMemberArray(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflMembers.find(self); return it != g_reflMembers.end() ? it->second.arrayTypeObj : nullptr; }
void ReflMemberDealloc(void *self, void *) {
    void *s = nullptr, *a = nullptr;
    { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflMembers.find(self); if (it != g_reflMembers.end()) { s = it->second.structTypeObj; a = it->second.arrayTypeObj; g_reflMembers.erase(it); } }
    if (s) (void)Msg<void *>(s, "release");
    if (a) (void)Msg<void *>(a, "release");
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}
uint64_t ReflArrayElemType(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArrays.find(self); return it != g_reflArrays.end() ? it->second.elementType : 0; }
uint64_t ReflArrayLen(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArrays.find(self); return it != g_reflArrays.end() ? it->second.arrayLength : 0; }
uint64_t ReflArrayStride(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArrays.find(self); return it != g_reflArrays.end() ? it->second.stride : 0; }
void *ReflArrayElemStruct(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArrays.find(self); return it != g_reflArrays.end() ? it->second.elemStructObj : nullptr; }
void *ReflArrayElemArray(void *self, void *) { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArrays.find(self); return it != g_reflArrays.end() ? it->second.elemArrayObj : nullptr; }
uint64_t ReflArrayDataType(void *, void *) { return 2; } // MTLDataTypeArray
void ReflArrayDealloc(void *self, void *) {
    void *s = nullptr, *a = nullptr;
    { std::lock_guard<std::mutex> l(g_reflMutex); auto it = g_reflArrays.find(self); if (it != g_reflArrays.end()) { s = it->second.elemStructObj; a = it->second.elemArrayObj; g_reflArrays.erase(it); } }
    if (s) (void)Msg<void *>(s, "release");
    if (a) (void)Msg<void *>(a, "release");
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}

void *DeviceNewRenderPipelineOpts(void *self, void *, void *desc, uint64_t, void **reflOut, void **errOut) {
    void *pipe = DeviceNewRenderPipeline(self, nullptr, desc, errOut);
    if (reflOut) {
        *reflOut = pipe ? BuildRenderPipelineReflectionObj(HandleOf(pipe)) : nullptr;
    }
    return pipe;
}

void *DeviceNewComputePipelineFn(void *self, void *, void *fn, void **errorOut) {
    const uint64_t fh = HandleOf(fn);
    if (!fh) {
        static std::atomic<uint32_t> s_cpMissingFnLogs {0};
        if (s_cpMissingFnLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "DeviceNewComputePipelineFn missing computeFunction pid=%{public}u fn=%{public}p",
                CurrentPid(), fn);
        }
        if (errorOut) *errorOut = MakeNSError("compute pipeline missing computeFunction");
        return nullptr;
    }
    uint64_t h = 0;
    {
        ScopedGuestWaitRelease releaseGate(IsBackboardProcess());
        h = hm_metal_objc_device_new_compute_pipeline(HandleOf(self), fh);
    }
    if (!h) {
        const std::string err = LastRustError();
        static std::atomic<uint32_t> s_cpFailLogs {0};
        const uint32_t n = s_cpFailLogs.fetch_add(1, std::memory_order_relaxed);
        if (n < 16 || (n % 120) == 0) {
            OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
                "DeviceNewComputePipelineFn FAILED pid=%{public}u fnHandle=%{public}llu err=%{public}s",
                CurrentPid(), (unsigned long long)fh, err.c_str());
        }
        if (errorOut) *errorOut = MakeNSError(err);
        return nullptr;
    }
    return MakeFacade(FacadeKind::ComputePipeline, h, self);
}

void *DeviceNewComputePipelineDesc(void *self, void *, void *desc, uint64_t, void **reflOut, void **errOut) {
    if (reflOut) *reflOut = nullptr;
    void *fn = desc ? Msg<void *>(desc, "computeFunction") : nullptr;
    return DeviceNewComputePipelineFn(self, nullptr, fn, errOut);
}
void *DeviceNewComputePipelineDescErr(void *self, void *, void *desc, void **errOut) {
    return DeviceNewComputePipelineDesc(self, nullptr, desc, 0, nullptr, errOut);
}
void *DeviceNewComputePipelineFnOpts(void *self, void *, void *fn, uint64_t, void **reflOut, void **errOut) {
    if (reflOut) *reflOut = nullptr;
    return DeviceNewComputePipelineFn(self, nullptr, fn, errOut);
}

void *DeviceNewSharedEvent(void *self, void *) {
    void *cls = Cls("HarmoniosMetalSharedEvent");
    if (!cls) return nullptr;
    void *obj = Msg<void *>(cls, "alloc");
    return obj;
}

// ============================================================================
// MTLLibrary & MTLFunction
// ============================================================================
uint64_t DeviceSharedMemSize(void *, void *) { return 4ULL * 1024ULL * 1024ULL * 1024ULL; }
uint64_t DeviceDedicatedMemSize(void *, void *) { return 0; }
void *LibraryFunctionNames(void *, void *) {
    void *arrCls = Cls("NSArray");
    return arrCls ? Msg<void *>(arrCls, "array") : nullptr;
}

int64_t LibraryType(void *, void *) { return 0; }

void *LibraryNewFunction(void *self, void *, void *nameNs) {
    const std::string name = FromNsString(nameNs);
    if (name.empty()) return nullptr;
    const uint64_t h = hm_metal_objc_library_new_function(HandleOf(self), name.c_str());
    if (!h) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "LibraryNewFunction FAILED pid=%{public}u name=%{public}s",
            CurrentPid(), name.c_str());
    }
    return MakeFacade(FacadeKind::Function, h, self);
}

// ---- Clean MTLFunctionConstantValues public-API recorder ----
struct RecordedConstant {
    bool useIndex = true;
    uint64_t index = 0;
    std::string name;
    uint64_t dataType = 0;
    std::vector<uint8_t> bytes;
};
struct ConstHookOrig {
    void (*setIdx)(void *, void *, const void *, uint64_t, uint64_t) = nullptr;
    void (*setRange)(void *, void *, const void *, uint64_t, NSRange) = nullptr;
    void (*setName)(void *, void *, const void *, uint64_t, void *) = nullptr;
    void (*reset)(void *, void *) = nullptr;
    void *(*copy)(void *, void *, void *) = nullptr;
    void (*dealloc)(void *, void *) = nullptr;
};
std::mutex gConstValsMutex;
std::unordered_map<void *, std::vector<RecordedConstant>> gConstValsMap;
std::unordered_map<uint32_t, ConstHookOrig> gConstHookOrigs;

ConstHookOrig GetConstOrig() {
    std::lock_guard<std::mutex> lock(gConstValsMutex);
    auto it = gConstHookOrigs.find(CurrentPid());
    return it != gConstHookOrigs.end() ? it->second : ConstHookOrig{};
}

size_t MtlDataTypeSize(uint64_t t) {
    switch (t) {
        case 53: case 45: case 49: return 1; // Bool, Char, UChar
        case 54: case 46: case 50: case 37: case 41: case 16: return 2; // *2(1B), Short, UShort, Half
        case 55: case 47: case 51: return 3; // *3(1B)
        case 56: case 48: case 52: case 38: case 42: case 17: case 29: case 33: case 3: return 4; // *4(1B), *2(2B), Int, UInt, Float
        case 39: case 43: case 18: return 6; // *3(2B)
        case 40: case 44: case 19: case 30: case 34: case 4: case 121: case 122: return 8; // *4(2B), *2(4B), Long, ULong
        case 31: case 35: case 5: return 12; // *3(4B)
        case 32: case 36: case 6: case 7: return 16; // *4(4B), Float2x2
        case 12: return 48; // Float3x3
        case 15: return 64; // Float4x4
        default: return 4;
    }
}

void RecordConstByIndex(void *self, const void *val, uint64_t type, uint64_t idx) {
    if (!self || !val) return;
    const size_t sz = MtlDataTypeSize(type);
    const auto *p = reinterpret_cast<const uint8_t *>(val);
    std::lock_guard<std::mutex> lock(gConstValsMutex);
    auto &vec = gConstValsMap[self];
    for (auto &c : vec) {
        if (c.useIndex && c.index == idx) {
            c.dataType = type;
            c.bytes.assign(p, p + sz);
            return;
        }
    }
    vec.push_back({true, idx, {}, type, std::vector<uint8_t>(p, p + sz)});
}

void HookSetConstIdx(void *self, void *sel, const void *val, uint64_t type, uint64_t idx) {
    RecordConstByIndex(self, val, type, idx);
    if (auto fn = GetConstOrig().setIdx) fn(self, sel, val, type, idx);
}
void HookSetConstRange(void *self, void *sel, const void *vals, uint64_t type, NSRange range) {
    if (vals && range.length > 0 && range.length < 256) {
        const size_t sz = MtlDataTypeSize(type);
        const auto *base = reinterpret_cast<const uint8_t *>(vals);
        for (uint64_t i = 0; i < range.length; ++i) {
            RecordConstByIndex(self, base + i * sz, type, range.location + i);
        }
    }
    if (auto fn = GetConstOrig().setRange) fn(self, sel, vals, type, range);
}
void HookSetConstName(void *self, void *sel, const void *val, uint64_t type, void *nameNs) {
    if (self && val && nameNs) {
        const std::string name = FromNsString(nameNs);
        const size_t sz = MtlDataTypeSize(type);
        const auto *p = reinterpret_cast<const uint8_t *>(val);
        std::lock_guard<std::mutex> lock(gConstValsMutex);
        auto &vec = gConstValsMap[self];
        bool updated = false;
        for (auto &c : vec) {
            if (!c.useIndex && c.name == name) {
                c.dataType = type;
                c.bytes.assign(p, p + sz);
                updated = true;
                break;
            }
        }
        if (!updated) vec.push_back({false, 0, name, type, std::vector<uint8_t>(p, p + sz)});
    }
    if (auto fn = GetConstOrig().setName) fn(self, sel, val, type, nameNs);
}
void HookConstReset(void *self, void *sel) {
    { std::lock_guard<std::mutex> lock(gConstValsMutex); gConstValsMap.erase(self); }
    if (auto fn = GetConstOrig().reset) fn(self, sel);
}
void *HookConstCopy(void *self, void *sel, void *zone) {
    auto fn = GetConstOrig().copy;
    void *copy = fn ? fn(self, sel, zone) : nullptr;
    if (copy) {
        std::lock_guard<std::mutex> lock(gConstValsMutex);
        if (auto it = gConstValsMap.find(self); it != gConstValsMap.end()) {
            gConstValsMap[copy] = it->second;
        }
    }
    return copy;
}
void HookConstDealloc(void *self, void *sel) {
    { std::lock_guard<std::mutex> lock(gConstValsMutex); gConstValsMap.erase(self); }
    if (auto fn = GetConstOrig().dealloc) fn(self, sel);
}

void InstallFunctionConstantValuesHooks() {
    const uint32_t pid = CurrentPid();
    {
        std::lock_guard<std::mutex> lock(gConstValsMutex);
        if (gConstHookOrigs.count(pid)) return;
    }
    void *cls = Cls("MTLFunctionConstantValuesInternal");
    if (!cls) cls = Cls("MTLFunctionConstantValues");
    if (!cls) return;
    ConstHookOrig orig {};
    auto swizzle = [&](const char *selName, void *newImp, void **origOut) {
        if (void *m = R().runtime.class_getInstanceMethod(cls, Sel(selName))) {
            *origOut = R().runtime.method_setImplementation(m, newImp);
        }
    };
    swizzle("setConstantValue:type:atIndex:", (void *)&HookSetConstIdx, (void **)&orig.setIdx);
    swizzle("setConstantValues:type:withRange:", (void *)&HookSetConstRange, (void **)&orig.setRange);
    swizzle("setConstantValue:type:withName:", (void *)&HookSetConstName, (void **)&orig.setName);
    swizzle("reset", (void *)&HookConstReset, (void **)&orig.reset);
    swizzle("copyWithZone:", (void *)&HookConstCopy, (void **)&orig.copy);
    swizzle("dealloc", (void *)&HookConstDealloc, (void **)&orig.dealloc);
    std::lock_guard<std::mutex> lock(gConstValsMutex);
    gConstHookOrigs[pid] = orig;
}

void ExtractConstantValues(void *constVals, std::vector<HmMetalFunctionConstantValue> &out,
    std::vector<std::vector<uint8_t>> &backing, std::vector<std::string> &names)
{
    if (!constVals) return;
    std::vector<RecordedConstant> snap;
    {
        std::lock_guard<std::mutex> lock(gConstValsMutex);
        if (auto it = gConstValsMap.find(constVals); it != gConstValsMap.end()) snap = it->second;
    }
    backing.reserve(snap.size());
    names.reserve(snap.size());
    out.reserve(snap.size());
    for (auto &c : snap) {
        backing.push_back(std::move(c.bytes));
        names.push_back(std::move(c.name));
        HmMetalFunctionConstantValue cv {};
        cv.use_index = c.useIndex ? 1 : 0;
        cv.index = c.index;
        cv.name = c.useIndex ? nullptr : names.back().c_str();
        cv.data_type = c.dataType;
        cv.bytes = backing.back().data();
        cv.byte_count = backing.back().size();
        out.push_back(cv);
    }
}

void *LibraryNewFunctionConstants(void *self, void *, void *nameNs, void *constVals, void **errOut) {
    const std::string name = FromNsString(nameNs);
    if (name.empty()) return nullptr;
    std::vector<HmMetalFunctionConstantValue> cvs;
    std::vector<std::vector<uint8_t>> backing;
    std::vector<std::string> names;
    ExtractConstantValues(constVals, cvs, backing, names);
    const uint64_t h = hm_metal_objc_library_new_function_descriptor(
        HandleOf(self), name.c_str(), 0, constVals ? 1 : 0, cvs.data(), cvs.size());
    if (!h) {
        const std::string err = LastRustError();
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
            "LibraryNewFunctionConstants FAILED pid=%{public}u fn=%{public}s cvs=%{public}zu err=%{public}s",
            CurrentPid(), name.c_str(), cvs.size(), err.c_str());
        if (errOut) *errOut = MakeNSError(err);
        return nullptr;
    }
    return MakeFacade(FacadeKind::Function, h, self);
}

void *LibraryNewFunctionDescriptor(void *self, void *, void *desc, void *, void **errOut) {
    if (!desc) return nullptr;
    void *nameNs = Msg<void *>(desc, "name");
    void *constVals = Responds(desc, "constantValues") ? Msg<void *>(desc, "constantValues") : nullptr;
    return LibraryNewFunctionConstants(self, nullptr, nameNs, constVals, errOut);
}
void *LibraryNewFunctionDescriptorNoArch(void *self, void *, void *desc, void **errOut) {
    return LibraryNewFunctionDescriptor(self, nullptr, desc, nullptr, errOut);
}
void *LibraryNewFunctionConstantsPL(void *self, void *, void *n, void *c, void *, void **e) {
    return LibraryNewFunctionConstants(self, nullptr, n, c, e);
}
void *LibraryNewSpecializedInternal(void *self, void *, void *d, void *, void *, void **e) {
    return LibraryNewFunctionDescriptor(self, nullptr, d, nullptr, e);
}

void *FunctionName(void *self, void *) {
    char buf[256] {};
    if (hm_metal_objc_function_name(HandleOf(self), buf, sizeof(buf)) == 0 && buf[0]) {
        return NsString(buf);
    }
    return NsString("");
}
uint64_t FunctionType(void *self, void *) { return hm_metal_objc_function_type(HandleOf(self)); }
struct ReflVertexAttrData {
    std::string name;
    uint64_t attributeIndex = 0;
    uint64_t attributeType = 0;
    bool active = true;
    bool patchData = false;
    bool patchControlPointData = false;
};
static std::unordered_map<void *, ReflVertexAttrData> g_reflVertexAttrs;

static void *ReflVertexAttrName(void *self, void *) {
    std::lock_guard<std::mutex> lock(g_reflMutex);
    auto it = g_reflVertexAttrs.find(self);
    return NsString(it != g_reflVertexAttrs.end() ? it->second.name.c_str() : "");
}
static uint64_t ReflVertexAttrIndex(void *self, void *) {
    std::lock_guard<std::mutex> lock(g_reflMutex);
    auto it = g_reflVertexAttrs.find(self);
    return it != g_reflVertexAttrs.end() ? it->second.attributeIndex : 0;
}
static uint64_t ReflVertexAttrType(void *self, void *) {
    std::lock_guard<std::mutex> lock(g_reflMutex);
    auto it = g_reflVertexAttrs.find(self);
    return it != g_reflVertexAttrs.end() ? it->second.attributeType : 0;
}
static bool ReflVertexAttrActive(void *self, void *) {
    std::lock_guard<std::mutex> lock(g_reflMutex);
    auto it = g_reflVertexAttrs.find(self);
    return it != g_reflVertexAttrs.end() ? it->second.active : false;
}
static bool ReflVertexAttrPatchData(void *self, void *) {
    std::lock_guard<std::mutex> lock(g_reflMutex);
    auto it = g_reflVertexAttrs.find(self);
    return it != g_reflVertexAttrs.end() ? it->second.patchData : false;
}
static bool ReflVertexAttrPatchCP(void *self, void *) {
    std::lock_guard<std::mutex> lock(g_reflMutex);
    auto it = g_reflVertexAttrs.find(self);
    return it != g_reflVertexAttrs.end() ? it->second.patchControlPointData : false;
}
static void ReflVertexAttrDealloc(void *self, void *) {
    {
        std::lock_guard<std::mutex> lock(g_reflMutex);
        g_reflVertexAttrs.erase(self);
    }
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}

void *FunctionVertexAttributes(void *self, void *) {
    const uint64_t fnHandle = HandleOf(self);
    if (!fnHandle) {
        void *arrCls = Cls("NSArray");
        return arrCls ? Msg<void *>(arrCls, "array") : nullptr;
    }
    HmMetalVertexAttrReflection raw[32] {};
    const size_t n = hm_metal_objc_function_vertex_attributes(fnHandle, raw, 32);
    const size_t count = n < 32 ? n : 32;
    void *vaCls = Cls("HMRealMetalVertexAttribute");
    std::vector<void *> objs;
    if (vaCls && count > 0) {
        objs.reserve(count);
        for (size_t i = 0; i < count; ++i) {
            void *obj = Msg<void *>(vaCls, "alloc");
            if (!obj) continue;
            ReflVertexAttrData d {};
            raw[i].name[sizeof(raw[i].name) - 1] = '\0';
            d.name = raw[i].name;
            d.attributeIndex = raw[i].attribute_index;
            d.attributeType = raw[i].attribute_type;
            d.active = raw[i].active != 0;
            d.patchData = raw[i].patch_data != 0;
            d.patchControlPointData = raw[i].patch_control_point_data != 0;
            {
                std::lock_guard<std::mutex> lock(g_reflMutex);
                g_reflVertexAttrs[obj] = std::move(d);
            }
            objs.push_back(obj);
        }
    }
    void *arr = MakeNsArray(objs);
    for (void *o : objs) (void)Msg<void *>(o, "release");
    return arr;
}

// ============================================================================
// MTLBuffer & MTLTexture
// ============================================================================
uint64_t BufferLength(void *self, void *) { return hm_metal_objc_buffer_length(HandleOf(self)); }
void *BufferContents(void *self, void *) { return hm_metal_objc_buffer_contents(HandleOf(self)); }
void BufferDidModifyRange(void *self, void *, NSRange) {
    if (!self) return;
    std::lock_guard<std::mutex> lock(R().handleMutex);
    if (auto it = R().handles.find(self); it != R().handles.end()) {
        if (it->second.noCopyPtr) it->second.noCopyDirty = true;
    }
}

void CheckBufferGlassSentinel(uint64_t bufHandle, uint64_t texHandle, uint64_t w, uint64_t h, uint64_t offset, uint64_t bpr) {
    if (w != 2 || h != 2 || !bufHandle || !texHandle) return;
    const uint64_t blen = hm_metal_objc_buffer_length(bufHandle);
    const auto *base = reinterpret_cast<const uint8_t *>(hm_metal_objc_buffer_contents(bufHandle));
    if (!base || offset >= blen) return;
    const uint8_t gid = DetectGlassSentinelId(base + offset, blen - offset, w, h, bpr);
    if (gid != 0) {
        hm_gpu_texture_set_glass_id(texHandle, gid);
        static std::atomic<uint32_t> s_bufSentLogs {0};
        if (s_bufSentLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                "Detected 2x2 glass sentinel id=%{public}u via BufferNewTexture tex=%{public}llu pid=%{public}u",
                (unsigned)gid, (unsigned long long)texHandle, CurrentPid());
        }
    } else {
        static std::atomic<uint32_t> s_rawBuf2x2 {0};
        if (s_rawBuf2x2.fetch_add(1, std::memory_order_relaxed) < 6) {
            const uint8_t *b = base + offset;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                "Raw 2x2 BufferNewTex pid=%{public}u bpr=%{public}llu px0=%{public}02x%{public}02x%{public}02x%{public}02x",
                CurrentPid(), (unsigned long long)bpr, b[0], b[1], b[2], b[3]);
        }
    }
}

void *BufferNewTexture(void *self, void *, void *desc, uint64_t offset, uint64_t bpr) {
    if (!desc) return nullptr;
    uint64_t w, h, d, mips, arr, samples, type, fmt, storage;
    uint32_t usage, swizzle;
    ReadTextureDescriptor(desc, w, h, d, mips, arr, samples, type, usage, fmt, storage, swizzle);
    const uint64_t bufH = HandleOf(self);
    const uint64_t handle = hm_metal_objc_buffer_new_texture(
        bufH, w, h, d, mips, arr, samples, type, usage, fmt, swizzle, offset, bpr, 0, 0);
    if (!handle) return nullptr;
    hm_gpu_texture_register(handle, 0, static_cast<uint32_t>(w), static_cast<uint32_t>(h), fmt);
    CheckBufferGlassSentinel(bufH, handle, w, h, offset, bpr);
    void *obj = MakeFacade(FacadeKind::Texture, handle, CommonParent(self, nullptr));
    if (obj) {
        void *retBuf = Msg<void *>(self, "retain");
        bool hasNoCopyTex = false;
        {
            std::lock_guard<std::mutex> lock(R().handleMutex);
            auto bufIt = R().handles.find(self);
            auto dstIt = R().handles.find(obj);
            if (dstIt != R().handles.end()) {
                auto &e = dstIt->second;
                e.parentBuffer = retBuf;
                e.bufferOffset = offset;
                e.bufferBytesPerRow = bpr;
                e.texWidth = w;
                e.texHeight = h;
                e.texDepth = std::max<uint64_t>(1, d);
                e.texMipCount = std::max<uint64_t>(1, mips);
                e.texArrayLen = std::max<uint64_t>(1, arr);
                e.texSampleCount = std::max<uint64_t>(1, samples);
                e.texType = type;
                e.texFormat = fmt;
                e.texUsage = usage;
                e.texStorage = storage;
                e.texResourceOptions = (storage << 4);
                e.texAllowGpuOptimized = true;
                e.texInfoValid = true;
                if (bufIt != R().handles.end() && bufIt->second.noCopyPtr && bufIt->second.noCopyLen > offset) {
                    e.noCopyPtr = bufIt->second.noCopyPtr;
                    e.noCopyLen = bufIt->second.noCopyLen;
                    e.noCopyBufHandle = bufH;
                    e.noCopyCopyOffset = offset;
                    const uint64_t avail = bufIt->second.noCopyLen - offset;
                    const uint64_t sliceBytes = (bpr > 0 && h > 0) ? (bpr * h) : avail;
                    e.noCopyCopyLen = std::min<uint64_t>(sliceBytes, avail);
                    e.noCopyDstPtr = bufIt->second.noCopyDstPtr;
                    e.noCopyDstLen = bufIt->second.noCopyDstLen;
                    e.noCopySyncedOnce = false;
                    e.noCopyDirty = true;
                    hasNoCopyTex = (e.noCopyCopyLen > 0);
                }
            }
        }
        if (hasNoCopyTex) {
            auto &slot = t_fastCache[FastCacheSlot(obj)];
            if (slot.obj == obj) slot.hasNoCopy = true;
        }
    }
    return obj;
}

void *BufferNewLinearTexture(void *self, void *, void *desc, uint64_t offset, uint64_t bpr, uint64_t bpi) {
    if (!desc) return nullptr;
    uint64_t w, h, d, mips, arr, samples, type, fmt, storage;
    uint32_t usage, swizzle;
    ReadTextureDescriptor(desc, w, h, d, mips, arr, samples, type, usage, fmt, storage, swizzle);
    const uint64_t bufH = HandleOf(self);
    const uint64_t handle = hm_metal_objc_buffer_new_texture(
        bufH, w, h, d, mips, arr, samples, type, usage, fmt, swizzle, offset, bpr, bpi, 1);
    if (!handle) return nullptr;
    hm_gpu_texture_register(handle, 0, static_cast<uint32_t>(w), static_cast<uint32_t>(h), fmt);
    CheckBufferGlassSentinel(bufH, handle, w, h, offset, bpr);
    void *obj = MakeFacade(FacadeKind::Texture, handle, CommonParent(self, nullptr));
    if (obj) {
        void *retBuf = Msg<void *>(self, "retain");
        bool hasNoCopyTex = false;
        {
            std::lock_guard<std::mutex> lock(R().handleMutex);
            auto bufIt = R().handles.find(self);
            auto dstIt = R().handles.find(obj);
            if (dstIt != R().handles.end()) {
                auto &e = dstIt->second;
                e.parentBuffer = retBuf;
                e.bufferOffset = offset;
                e.bufferBytesPerRow = bpr;
                e.texWidth = w;
                e.texHeight = h;
                e.texDepth = std::max<uint64_t>(1, d);
                e.texMipCount = std::max<uint64_t>(1, mips);
                e.texArrayLen = std::max<uint64_t>(1, arr);
                e.texSampleCount = std::max<uint64_t>(1, samples);
                e.texType = type;
                e.texFormat = fmt;
                e.texUsage = usage;
                e.texStorage = storage;
                e.texResourceOptions = (storage << 4);
                e.texAllowGpuOptimized = true;
                e.texInfoValid = true;
                if (bufIt != R().handles.end() && bufIt->second.noCopyPtr && bufIt->second.noCopyLen > offset) {
                    e.noCopyPtr = bufIt->second.noCopyPtr;
                    e.noCopyLen = bufIt->second.noCopyLen;
                    e.noCopyBufHandle = bufH;
                    e.noCopyCopyOffset = offset;
                    const uint64_t avail = bufIt->second.noCopyLen - offset;
                    const uint64_t sliceBytes = (bpr > 0 && h > 0) ? (bpr * h) : avail;
                    e.noCopyCopyLen = std::min<uint64_t>(sliceBytes, avail);
                    e.noCopyDstPtr = bufIt->second.noCopyDstPtr;
                    e.noCopyDstLen = bufIt->second.noCopyDstLen;
                    e.noCopySyncedOnce = false;
                    e.noCopyDirty = true;
                    hasNoCopyTex = (e.noCopyCopyLen > 0);
                }
            }
        }
        if (hasNoCopyTex) {
            auto &slot = t_fastCache[FastCacheSlot(obj)];
            if (slot.obj == obj) slot.hasNoCopy = true;
        }
    }
    return obj;
}

bool GetTexInfo(void *self, HmMetalTextureInfo &out) {
    if (!self) return false;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto it = R().handles.find(self);
        if (it != R().handles.end() && it->second.texInfoValid) {
            const auto &e = it->second;
            out.device_registry_id = e.texDeviceRegistryId;
            out.pixel_format = e.texFormat;
            out.texture_type = e.texType;
            out.width = e.texWidth;
            out.height = e.texHeight;
            out.depth = e.texDepth;
            out.mipmap_level_count = e.texMipCount;
            out.array_length = e.texArrayLen;
            out.sample_count = e.texSampleCount;
            out.usage = e.texUsage;
            out.storage_mode = e.texStorage;
            out.cpu_cache_mode = e.texCpuCacheMode;
            out.hazard_tracking_mode = e.texHazardTrackingMode;
            out.resource_options = e.texResourceOptions;
            out.allow_gpu_optimized_contents = e.texAllowGpuOptimized ? 1 : 0;
            return true;
        }
    }
    if (hm_metal_objc_texture_info(HandleOf(self), &out) != 0) return false;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        if (auto it = R().handles.find(self); it != R().handles.end()) {
            auto &e = it->second;
            e.texDeviceRegistryId = out.device_registry_id;
            e.texFormat = out.pixel_format;
            e.texType = out.texture_type;
            e.texWidth = out.width;
            e.texHeight = out.height;
            e.texDepth = out.depth;
            e.texMipCount = out.mipmap_level_count;
            e.texArrayLen = out.array_length;
            e.texSampleCount = out.sample_count;
            e.texUsage = out.usage;
            e.texStorage = out.storage_mode;
            e.texCpuCacheMode = out.cpu_cache_mode;
            e.texHazardTrackingMode = out.hazard_tracking_mode;
            e.texResourceOptions = out.resource_options;
            e.texAllowGpuOptimized = (out.allow_gpu_optimized_contents != 0);
            e.texInfoValid = true;
        }
    }
    return true;
}

uint64_t TexWidth(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.width : 0; }
uint64_t TexHeight(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.height : 0; }
uint64_t TexDepth(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.depth : 1; }
uint64_t TexMipCount(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.mipmap_level_count : 1; }
uint64_t TexArrayLen(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.array_length : 1; }
uint64_t TexSamples(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.sample_count : 1; }
uint64_t TexType(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.texture_type : 2; }
uint64_t TexFormat(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.pixel_format : 0; }
uint64_t TexUsage(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.usage : 0; }
uint64_t TexStorage(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.storage_mode : 0; }
uint64_t TexCpuCacheMode(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.cpu_cache_mode : 0; }
uint64_t TexHazardTrackingMode(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.hazard_tracking_mode : 0; }
uint64_t TexResourceOptions(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? i.resource_options : 0; }
bool TexAllowGpuOptimized(void *s, void *) { HmMetalTextureInfo i {}; return GetTexInfo(s, i) ? (i.allow_gpu_optimized_contents != 0) : true; }
uint64_t TexProtectionOptions(void *s, void *) { return hm_metal_objc_texture_protection_options(HandleOf(s)); }
uint64_t TexAllocatedSize(void *s, void *) {
    HmMetalTextureInfo i {};
    if (!GetTexInfo(s, i)) return 0;
    uint64_t bw = 1, bh = 1, bpb = 4;
    PixelFormatBlockInfo(i.pixel_format, bw, bh, bpb);
    const uint64_t bx = (std::max<uint64_t>(1, i.width) + bw - 1) / bw;
    const uint64_t by = (std::max<uint64_t>(1, i.height) + bh - 1) / bh;
    const uint64_t d = std::max<uint64_t>(1, i.depth);
    const uint64_t arr = std::max<uint64_t>(1, i.array_length);
    const uint64_t smp = std::max<uint64_t>(1, i.sample_count);
    return bx * by * bpb * d * arr * smp;
}
MTLResourceID TexGpuResourceID(void *s, void *) { return {HandleOf(s)}; }
uint64_t TexParentRelativeLevel(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.parentRelativeLevel : 0;
}
uint64_t TexParentRelativeSlice(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.parentRelativeSlice : 0;
}
uint64_t TexPurgeable(void *, void *, uint64_t st) { return st == 1 ? 2 : st; }
void *TexIOSurface(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.iosurface : nullptr;
}
uint64_t TexIOSurfacePlane(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.iosurfacePlane : 0;
}
void *TexParentTexture(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.parentTexture : nullptr;
}
void *TexBuffer(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.parentBuffer : nullptr;
}
uint64_t TexBufferOffset(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.bufferOffset : 0;
}
uint64_t TexBufferBytesPerRow(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.bufferBytesPerRow : 0;
}
void *TexRootResource(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    if (it == R().handles.end()) return nullptr;
    if (it->second.parentTexture) return it->second.parentTexture;
    return it->second.parentBuffer;
}
MTLTextureSwizzleChannels TexSwizzle(void *self, void *) {
    const uint32_t s = hm_metal_objc_texture_swizzle(HandleOf(self));
    return {uint8_t(s & 0xFF), uint8_t((s >> 8) & 0xFF), uint8_t((s >> 16) & 0xFF), uint8_t((s >> 24) & 0xFF)};
}

void *WrapTexView(void *self, uint64_t viewHandle, uint64_t relLevel = 0, uint64_t relSlice = 0) {
    if (!viewHandle) return nullptr;
    const uint64_t parentHandle = HandleOf(self);
    hm_gpu_texture_inherit_view(parentHandle, viewHandle);
    void *obj = MakeFacade(FacadeKind::Texture, viewHandle, CommonParent(self, nullptr));
    if (obj) {
        void *retParent = Msg<void *>(self, "retain");
        bool hasNoCopyView = false;
        {
            std::lock_guard<std::mutex> lock(R().handleMutex);
            auto srcIt = R().handles.find(self);
            auto dstIt = R().handles.find(obj);
            if (srcIt != R().handles.end() && dstIt != R().handles.end()) {
                dstIt->second.parentTexture = retParent;
                dstIt->second.parentRelativeLevel = srcIt->second.parentRelativeLevel + relLevel;
                dstIt->second.parentRelativeSlice = srcIt->second.parentRelativeSlice + relSlice;
                dstIt->second.geometry = srcIt->second.geometry;
                dstIt->second.iosurfaceId = srcIt->second.iosurfaceId;
                dstIt->second.iosurface = srcIt->second.iosurface ? Msg<void *>(srcIt->second.iosurface, "retain") : nullptr;
                dstIt->second.iosurfacePlane = srcIt->second.iosurfacePlane;
                dstIt->second.noCopyPtr = srcIt->second.noCopyPtr;
                dstIt->second.noCopyLen = srcIt->second.noCopyLen;
                dstIt->second.noCopyBufHandle = srcIt->second.noCopyBufHandle;
                dstIt->second.noCopyCopyOffset = srcIt->second.noCopyCopyOffset;
                dstIt->second.noCopyCopyLen = srcIt->second.noCopyCopyLen;
                dstIt->second.noCopyDstPtr = srcIt->second.noCopyDstPtr;
                dstIt->second.noCopyDstLen = srcIt->second.noCopyDstLen;
                dstIt->second.noCopySyncedOnce = false;
                dstIt->second.noCopyDirty = true;
                hasNoCopyView = (dstIt->second.noCopyPtr != nullptr &&
                    dstIt->second.noCopyBufHandle != 0 && dstIt->second.noCopyCopyLen > 0);
            }
        }
        if (hasNoCopyView) {
            auto &slot = t_fastCache[FastCacheSlot(obj)];
            if (slot.obj == obj) slot.hasNoCopy = true;
        }
    }
    return obj;
}

void *TexNewViewFmt(void *self, void *, uint64_t fmt) {
    return WrapTexView(self, hm_metal_objc_texture_new_view(HandleOf(self), fmt), 0, 0);
}
void *TexNewViewRange(void *self, void *, uint64_t fmt, uint64_t type, NSRange levels, NSRange slices) {
    return WrapTexView(self, hm_metal_objc_texture_new_view_range(
        HandleOf(self), fmt, type, levels.location, levels.length, slices.location, slices.length),
        levels.location, slices.location);
}
void *TexNewViewSwizzle(void *self, void *, uint64_t fmt, uint64_t type, NSRange levels, NSRange slices,
    MTLTextureSwizzleChannels swiz)
{
    return WrapTexView(self, hm_metal_objc_texture_new_view_swizzle(
        HandleOf(self), fmt, type, levels.location, levels.length, slices.location, slices.length, PackSwizzle(swiz)),
        levels.location, slices.location);
}

static size_t ComputeRegionByteLen(void *texObj, const MTLRegion &r, uint64_t bpr, uint64_t bpi) {
    uint64_t bw = 1, bh = 1, bpb = 4;
    const uint64_t fmt = TexFormat(texObj, nullptr);
    PixelFormatBlockInfo(fmt, bw, bh, bpb);
    const uint64_t depth = std::max<uint64_t>(1, r.size.depth);
    const bool isPvrtc = (fmt >= 160 && fmt <= 167);
    uint64_t bx = (std::max<uint64_t>(1, r.size.width) + bw - 1) / bw;
    uint64_t by = (std::max<uint64_t>(1, r.size.height) + bh - 1) / bh;
    if (isPvrtc) {
        bx = std::max<uint64_t>(2, bx);
        by = std::max<uint64_t>(2, by);
    }
    if (bpi > 0) {
        return static_cast<size_t>(std::max<uint64_t>(bpi * depth, bpr * by * depth));
    }
    if (bpr > 0) {
        return static_cast<size_t>(bpr * by * depth);
    }
    return static_cast<size_t>(bx * by * bpb * depth);
}

void TexReplaceRegionSlice(void *self, void *, MTLRegion r, uint64_t level, uint64_t slice,
    const void *bytes, uint64_t bpr, uint64_t bpi)
{
    if (!bytes) return;
    const uint64_t h = HandleOf(self);
    const size_t len = ComputeRegionByteLen(self, r, bpr, bpi);
    const uint8_t gid = DetectGlassSentinelId(reinterpret_cast<const uint8_t *>(bytes), len, r.size.width, r.size.height, bpr);
    if (gid != 0) {
        hm_gpu_texture_set_glass_id(h, gid);
        static std::atomic<uint32_t> s_sentLogs {0};
        if (s_sentLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                "Detected 2x2 glass sentinel id=%{public}u via replaceRegion tex=%{public}llu pid=%{public}u",
                (unsigned)gid, (unsigned long long)h, CurrentPid());
        }
    } else if (r.size.width == 2 && r.size.height == 2) {
        static std::atomic<uint32_t> s_raw2x2 {0};
        if (s_raw2x2.fetch_add(1, std::memory_order_relaxed) < 6) {
            const auto *b = reinterpret_cast<const uint8_t *>(bytes);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                "Raw 2x2 replaceRegion pid=%{public}u bpr=%{public}llu px0=%{public}02x%{public}02x%{public}02x%{public}02x px1=%{public}02x%{public}02x%{public}02x%{public}02x",
                CurrentPid(), (unsigned long long)bpr, b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]);
        }
    }
    HmMetalRegion reg {r.origin.x, r.origin.y, r.origin.z, r.size.width, r.size.height, r.size.depth};
    const int32_t rc = hm_metal_objc_texture_replace_region(h, bytes, len, bpr, bpi, &reg, level, slice);
    if (rc != 0) {
        static std::atomic<uint32_t> s_repFails {0};
        if (s_repFails.fetch_add(1, std::memory_order_relaxed) < 32) {
            const char *err = hm_metal_objc_last_error() ? hm_metal_objc_last_error() : "";
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "TexReplaceRegion FAILED pid=%{public}u fmt=%{public}llu size=%{public}llux%{public}llu lvl=%{public}llu bpr=%{public}llu bpi=%{public}llu len=%{public}zu err=%{public}s",
                CurrentPid(), (unsigned long long)TexFormat(self, nullptr),
                (unsigned long long)r.size.width, (unsigned long long)r.size.height,
                (unsigned long long)level, (unsigned long long)bpr, (unsigned long long)bpi,
                len, err);
        }
    }
}
void TexReplaceRegion(void *self, void *, MTLRegion r, uint64_t level, const void *bytes, uint64_t bpr) {
    TexReplaceRegionSlice(self, nullptr, r, level, 0, bytes, bpr, 0);
}

void TexGetBytesSlice(void *self, void *, void *out, uint64_t bpr, uint64_t bpi, MTLRegion r, uint64_t level, uint64_t slice) {
    if (!out) return;
    const size_t len = ComputeRegionByteLen(self, r, bpr, bpi);
    HmMetalRegion reg {r.origin.x, r.origin.y, r.origin.z, r.size.width, r.size.height, r.size.depth};
    const int32_t rc = hm_metal_objc_texture_get_bytes(HandleOf(self), out, len, bpr, bpi, &reg, level, slice);
    if (rc != 0) {
        static std::atomic<uint32_t> s_getBytesFails {0};
        const uint32_t n = s_getBytesFails.fetch_add(1, std::memory_order_relaxed);
        if (n < 16 || (n % 120) == 0) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "TexGetBytes FAILED rc=%{public}d pid=%{public}u storage=%{public}llu fmt=%{public}llu size=%{public}llux%{public}llu bpr=%{public}llu len=%{public}zu err=%{public}s",
                rc, CurrentPid(), (unsigned long long)TexStorage(self, nullptr),
                (unsigned long long)TexFormat(self, nullptr),
                (unsigned long long)r.size.width, (unsigned long long)r.size.height,
                (unsigned long long)bpr, len, LastRustError().c_str());
        }
    }
}
void TexGetBytes(void *self, void *, void *out, uint64_t bpr, MTLRegion r, uint64_t level) {
    TexGetBytesSlice(self, nullptr, out, bpr, 0, r, level, 0);
}

// ============================================================================
// MTLCommandQueue & MTLCommandBuffer (O(1) Rust Pending CB Queue!)
// ============================================================================
void *QueueCommandBuffer(void *self, void *) {
    DrainReadyCommandBuffers();
    return Autorelease(MakeFacade(FacadeKind::CommandBuffer, hm_metal_objc_queue_command_buffer(HandleOf(self)), self));
}
void *QueueCommandBufferDesc(void *self, void *, void *) { return QueueCommandBuffer(self, nullptr); }

void CBAddCompletedHandler(void *self, void *cmd, void *block) {
    if (block) {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        if (auto it = R().handles.find(self); it != R().handles.end()) {
            it->second.hasCompletionHandler = true;
        }
    }
    if (R().entries.addCompletedHandler) {
        hm::probe::SyncCurrentGuestX18();
        R().entries.addCompletedHandler(self, cmd, block);
        hm::probe::SyncCurrentGuestX18();
    }
}

// Lock-free per-PID GPU telemetry for SimFps1s hotspot attribution
struct GpuPidSlot {
    std::atomic<uint32_t> pid {0};
    std::atomic<uint32_t> commits {0};
    std::atomic<uint32_t> passes {0};
    std::atomic<uint32_t> draws {0};
    std::atomic<uint64_t> waitUs {0};
};
constexpr size_t kGpuPidSlots = 64;
GpuPidSlot g_gpuPidSlots[kGpuPidSlots];

GpuPidSlot *SlotForGpuPid(uint32_t pid) {
    if (pid == 0) return nullptr;
    const size_t start = (pid * 2654435761U) & (kGpuPidSlots - 1);
    for (size_t i = 0; i < kGpuPidSlots; ++i) {
        auto &slot = g_gpuPidSlots[(start + i) & (kGpuPidSlots - 1)];
        uint32_t cur = slot.pid.load(std::memory_order_relaxed);
        if (cur == pid) return &slot;
        if (cur == 0) {
            if (slot.pid.compare_exchange_strong(cur, pid, std::memory_order_acq_rel, std::memory_order_relaxed)) {
                return &slot;
            }
            if (cur == pid) return &slot;
        }
    }
    return nullptr;
}

void RecordGpuPidCommit(uint32_t pid) {
    if (auto *s = SlotForGpuPid(pid)) s->commits.fetch_add(1, std::memory_order_relaxed);
}
void RecordGpuPidPass(uint32_t pid) {
    if (auto *s = SlotForGpuPid(pid)) s->passes.fetch_add(1, std::memory_order_relaxed);
}
void RecordGpuPidDraw(uint32_t pid) {
    if (auto *s = SlotForGpuPid(pid)) s->draws.fetch_add(1, std::memory_order_relaxed);
}
void RecordGpuPidWaitUs(uint32_t pid, uint64_t us) {
    if (auto *s = SlotForGpuPid(pid)) s->waitUs.fetch_add(us, std::memory_order_relaxed);
}

void BoostCurrentThreadQoS(uint32_t pid) {
#if defined(__OHOS__)
    thread_local bool s_boosted = false;
    if (s_boosted) return;
    const uint32_t bbPid = g_backboardPid.load(std::memory_order_relaxed);
    const bool isStandalone = !hm::probe::CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire);
    const bool isCompositor = isStandalone || (bbPid != 0 && pid == bbPid) || pid == 25;
    bool isInteractiveUserApp = false;
    if (!isCompositor) {
        const auto &argv = hm::probe::CurrentSession().customArgv;
        if (!argv.empty()) {
            const std::string &exe = argv[0];
            isInteractiveUserApp =
                exe.find(".app/") != std::string::npos &&
                exe.find(".appex/") == std::string::npos &&
                exe.find("Spotlight.app/") == std::string::npos &&
                exe.find("PosterBoard") == std::string::npos;
        }
    }
    // Boost backboardd (compositor), SpringBoard (pid 25), and foreground user app
    // Metal render threads (e.g. Unity GfxDeviceWorker) to USER_INTERACTIVE; keep
    // background wallpaper/widget/Spotlight/daemon GPU threads on efficiency cores.
    if (!isCompositor && !isInteractiveUserApp) return;
    s_boosted = true;
    using SetQosFn = int (*)(int);
    static SetQosFn s_setQos = []() -> SetQosFn {
        if (void *lib = dlopen("libqos.so", RTLD_NOW | RTLD_LOCAL)) {
            return reinterpret_cast<SetQosFn>(dlsym(lib, "OH_QoS_SetThreadQoS"));
        }
        return nullptr;
    }();
    if (s_setQos) {
        (void)s_setQos(5); // QOS_USER_INTERACTIVE
    }
    if (isInteractiveUserApp) {
        (void)setpriority(PRIO_PROCESS, 0, 2);
    }
    hm_vpm_pin_perf_cores(0);
#else
    (void)pid;
#endif
}

void CBCommit(void *self, void *) {
    const uint32_t curPid = CurrentPid();
    const uint32_t bbPid = g_backboardPid.load(std::memory_order_relaxed);
    const bool isBb = (bbPid != 0 && curPid == bbPid);
    ScopedBbTimer bbTimer(curPid, g_bbCommitUs);
    BoostCurrentThreadQoS(curPid);
    RecordGpuPidCommit(curPid);
    const uint64_t h = HandleOf(self);
    if (!h) return;
    bool hasCompHandler = false;
    bool hasPresentDrawables = false;
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto it = R().handles.find(self);
        if (it != R().handles.end()) {
            if (it->second.committed) return;
            it->second.committed = true;
            it->second.completionRetain = true;
            hasCompHandler = it->second.hasCompletionHandler;
            hasPresentDrawables = !it->second.presentDrawables.empty();
        }
    }
    hm_gpu_cb_flush_iosurface_writes(h);
    MsgVoid(self, "retain");
    int32_t commitRc = 0;
    {
        ScopedGuestWaitRelease releaseGate(isBb);
        commitRc = hm_metal_objc_command_buffer_commit(h);
    }
    if (commitRc != 0) {
        static std::atomic<uint32_t> s_commitFails {0};
        if (s_commitFails.fetch_add(1, std::memory_order_relaxed) < 16) {
            const char *err = hm_metal_objc_last_error() ? hm_metal_objc_last_error() : "";
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "CBCommit FAILED pid=%{public}u cb=%{public}llu err=%{public}s",
                curPid, (unsigned long long)h, err);
        }
    }
    hm_gpu_cb_enqueue_pending(curPid, h, reinterpret_cast<uintptr_t>(self));
    // Non-backboardd processes (CoreImage in iconservicesagent, MPS in SpringBoard/apps,
    // and CAMetalLayer drawables in wallpaper extensions / Metal apps) may attach
    // `addCompletedHandler:` or `presentDrawable:` without calling `waitUntilCompleted`.
    // Wait for GPU completion before invoking completion handlers or `-[CAMetalDrawable present]`
    // so backboardd/CARenderServer always composites finished IOSurface pixels.
    const bool inStandaloneCaRender =
        !hm::probe::CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) &&
        R().layerTarget.busy.load(std::memory_order_relaxed);
    if ((hasCompHandler || hasPresentDrawables) && !isBb && !inStandaloneCaRender) {
        const auto t0 = std::chrono::steady_clock::now();
        {
            ScopedGuestWaitRelease releaseGate(false);
            hm_metal_objc_command_buffer_wait(h, 5000);
        }
        const auto us = static_cast<uint64_t>(
            std::chrono::duration_cast<std::chrono::microseconds>(
                std::chrono::steady_clock::now() - t0).count());
        RecordGpuPidWaitUs(curPid, us);
    }
    DrainReadyCommandBuffers();
}

bool CBCommitAndWaitUntilSubmitted(void *self, void *) {
    CBCommit(self, nullptr);
    return true;
}

void CBWait(void *self, void *) {
    const uint64_t h = HandleOf(self);
    if (h) {
        const auto t0 = std::chrono::steady_clock::now();
        {
            ScopedGuestWaitRelease releaseGate(IsBackboardProcess());
            hm_metal_objc_command_buffer_wait(h, 5000);
        }
        const auto us = static_cast<uint64_t>(
            std::chrono::duration_cast<std::chrono::microseconds>(
                std::chrono::steady_clock::now() - t0).count());
        RecordGpuPidWaitUs(CurrentPid(), us);
    }
    DrainReadyCommandBuffers();
}
void CBWaitScheduled(void *self, void *) { DrainReadyCommandBuffers(); }
uint64_t CBStatus(void *self, void *) {
    const int32_t st = hm_metal_objc_command_buffer_status(HandleOf(self));
    return st >= 0 ? static_cast<uint64_t>(st) : 5;
}
void CBSetProtectionOptions(void *self, void *, uint64_t opts) {
    hm_metal_objc_command_buffer_set_protection_options(HandleOf(self), opts);
    std::lock_guard<std::mutex> lock(R().handleMutex);
    if (auto it = R().handles.find(self); it != R().handles.end()) it->second.protectionOptions = opts;
}
uint64_t CBProtectionOptions(void *self, void *) {
    std::lock_guard<std::mutex> lock(R().handleMutex);
    auto it = R().handles.find(self);
    return it != R().handles.end() ? it->second.protectionOptions : 0;
}
bool QueueSetGPUPriority(void *, void *, uint64_t) { return true; }
bool QueueSetGPUPriorityOff(void *, void *, uint64_t, uint16_t) { return true; }
void CBPresentDrawable(void *self, void *, void *drawable) {
    if (!drawable) return;
    void *ret = Msg<void *>(drawable, "retain");
    std::lock_guard<std::mutex> lock(R().handleMutex);
    if (auto it = R().handles.find(self); it != R().handles.end()) {
        it->second.presentDrawables.push_back(ret);
    } else if (ret) {
        MsgVoid(ret, "release");
    }
}
void CBPresentDrawableTime(void *s, void *, void *d, double) { CBPresentDrawable(s, nullptr, d); }

bool DrainReadyCommandBuffers() {
    std::lock_guard<std::recursive_mutex> drainLock(R().cbDrainMutex);
    uintptr_t ready[64] {};
    const size_t n = hm_gpu_cb_drain_completed(CurrentPid(), ready, 64);
    for (size_t i = 0; i < n; ++i) {
        void *cb = reinterpret_cast<void *>(ready[i]);
        if (!cb) continue;
        bool needSched = false, needComp = false, needRel = false;
        std::vector<void *> drawables;
        {
            std::lock_guard<std::mutex> lock(R().handleMutex);
            auto it = R().handles.find(cb);
            if (it == R().handles.end()) continue;
            needSched = !it->second.scheduledNotified;
            needComp = !it->second.completedNotified;
            it->second.scheduledNotified = true;
            it->second.completedNotified = true;
            drawables.swap(it->second.presentDrawables);
            needRel = it->second.completionRetain;
            it->second.completionRetain = false;
        }
        if (needSched && R().entries.notifyScheduled) {
            R().entries.notifyScheduled(cb, Sel("didScheduleWithStartTime:endTime:error:"), 0, 0, nullptr);
        }
        if (needComp) {
            for (void *d : drawables) {
                if (d) {
                    MsgVoid(d, "present");
                    MsgVoid(d, "release");
                }
            }
            if (R().entries.notifyCompleted) {
                R().entries.notifyCompleted(cb, Sel("didCompleteWithStartTime:endTime:error:"), 0, 0, nullptr);
            }
        }
        if (needRel) MsgVoid(cb, "release");
    }
    return n > 0;
}

// ============================================================================
// MTLRenderCommandEncoder (TLS State Dedup + Rust Glass Batch Flush!)
// ============================================================================
static std::atomic<bool> g_anyGlassRegistered {false};
static inline bool HasAnyGlassFast() {
    return g_anyGlassRegistered.load(std::memory_order_acquire);
}

thread_local void *t_activePartialTarget = nullptr;

struct TlsActiveEncoder {
    RendererSessionState *session = nullptr;
    void *encObj = nullptr;
    uint64_t encHandle = 0;
    bool glassTracked = false;
    RenderGeometry geometry {};
    bool hasPipeline = false;
    uint64_t pipeline = 0;
    bool hasDepthStencil = false;
    uint64_t depthStencil = 0;
    bool hasCullMode = false;
    uint64_t cullMode = 0;
    bool hasFrontFace = false;
    uint64_t frontFace = 0;
    bool hasTriFill = false;
    uint64_t triFill = 0;
    bool hasDepthClip = false;
    uint64_t depthClip = 0;
    bool hasStencilRef = false;
    uint32_t stencilFront = 0, stencilBack = 0;
    bool hasBlendColor = false;
    float blendR = 0.0f, blendG = 0.0f, blendB = 0.0f, blendA = 0.0f;
    bool hasViewport = false;
    MTLViewport viewport {};
    bool hasScissor = false;
    MTLScissorRect scissor {};
    std::array<uint64_t, 16> vSamp {};
    std::array<bool, 16> vSampSet {};
    std::array<uint64_t, 16> fSamp {};
    std::array<bool, 16> fSampSet {};
    std::array<uint64_t, 16> vTex {};
    std::array<bool, 16> vTexSet {};
    std::array<uint64_t, 16> fTex {};
    std::array<bool, 16> fTexSet {};
};
thread_local TlsActiveEncoder t_activeEnc {};

inline void ResetTlsActiveEncoder(RendererSessionState *sess, void *encObj, uint64_t encHandle,
    const RenderGeometry &geom)
{
    t_activeEnc = {};
    t_activeEnc.session = sess;
    t_activeEnc.encObj = encObj;
    t_activeEnc.encHandle = encHandle;
    t_activeEnc.geometry = geom;
}

inline void ClearTlsActiveEncoder(void *encObj = nullptr) {
    if (!encObj || t_activeEnc.encObj == encObj) {
        t_activeEnc.encObj = nullptr;
        t_activeEnc.encHandle = 0;
        t_activeEnc.glassTracked = false;
    }
}

inline bool MatchTlsActiveEncoder(void *self, uint64_t eh) {
    return t_activeEnc.session == &R() && t_activeEnc.encObj == self && t_activeEnc.encHandle == eh;
}

void ApplyEncoderSwap(void *encFacade, const HmGpuDrawAction &act) {
    if (!act.swapped) return;
    static std::atomic<uint32_t> s_swapLogs {0};
    if (s_swapLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
            "GlassBatch swapped enc=%{public}llu cmd=%{public}llu pid=%{public}u",
            (unsigned long long)act.new_enc_handle, (unsigned long long)act.new_cmd_handle, CurrentPid());
    }
    RenderGeometry prevGeom {};
    {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto ef = R().handles.find(encFacade);
        if (ef != R().handles.end()) {
            void *cbFacade = ef->second.parent;
            prevGeom = ef->second.geometry;
            ef->second.handle = act.new_enc_handle;
            if (cbFacade) {
                if (auto cf = R().handles.find(cbFacade); cf != R().handles.end()) {
                    cf->second.handle = act.new_cmd_handle;
                }
            }
        }
    }
    if (act.new_enc_handle) {
        ResetTlsActiveEncoder(&R(), encFacade, act.new_enc_handle, prevGeom);
        t_activeEnc.glassTracked = true;
    } else {
        ClearTlsActiveEncoder(encFacade);
    }
    InvalidateHandleCache();
}

// ---- Render pass encoder ----

template <typename Ret = void *, typename... Args>
inline Ret MsgFast(MsgSendFn msgSend, void *obj, void *sel, Args... args) {
    if (!obj || !sel || !msgSend) return Ret{};
    auto fn = reinterpret_cast<Ret (*)(void *, void *, Args...)>(msgSend);
    return fn(obj, sel, args...);
}

template <typename... Args>
inline void MsgFastVoid(MsgSendFn msgSend, void *obj, void *sel, Args... args) {
    if (!obj || !sel || !msgSend) return;
    auto fn = reinterpret_cast<void (*)(void *, void *, Args...)>(msgSend);
    fn(obj, sel, args...);
}

void *CBRenderEncoder(void *self, void *, void *desc) {
    if (!desc) return nullptr;
    const uint32_t curPid = CurrentPid();
    ScopedBbTimer bbTimer(curPid, g_bbEncUs);
    const uint64_t cbHandle = HandleOf(self);
    if (!cbHandle) return nullptr;
    HmMetalRenderPassInfoEx info {};
    auto &tls = GetTlsObjcCache(&R());
    if (__builtin_expect(!tls.msgSend, 0)) {
        tls.msgSend = GuestFn<MsgSendFn>(hm::probe::GuestObjcRuntimeSymbol("_objc_msgSend"));
    }
    const MsgSendFn msgSend = tls.msgSend;
    if (__builtin_expect(!tls.rpSels.ready, 0)) {
        tls.rpSels.colorAttachments = Sel("colorAttachments");
        tls.rpSels.descAtIdx = Sel("_descriptorAtIndex:");
        tls.rpSels.objAtIdx = Sel("objectAtIndexedSubscript:");
        tls.rpSels.texture = Sel("texture");
        tls.rpSels.level = Sel("level");
        tls.rpSels.slice = Sel("slice");
        tls.rpSels.depthPlane = Sel("depthPlane");
        tls.rpSels.loadAction = Sel("loadAction");
        tls.rpSels.storeAction = Sel("storeAction");
        tls.rpSels.clearColor = Sel("clearColor");
        tls.rpSels.resolveTexture = Sel("resolveTexture");
        tls.rpSels.resolveLevel = Sel("resolveLevel");
        tls.rpSels.resolveSlice = Sel("resolveSlice");
        tls.rpSels.resolveDepthPlane = Sel("resolveDepthPlane");
        tls.rpSels.cls = Sel("class");
        tls.rpSels.respondsToSel = Sel("respondsToSelector:");
        tls.rpSels.depthAttachment = Sel("depthAttachment");
        tls.rpSels.clearDepth = Sel("clearDepth");
        tls.rpSels.stencilAttachment = Sel("stencilAttachment");
        tls.rpSels.clearStencil = Sel("clearStencil");
        tls.rpSels.rtArrayLength = Sel("renderTargetArrayLength");
        tls.rpSels.rtWidth = Sel("renderTargetWidth");
        tls.rpSels.rtHeight = Sel("renderTargetHeight");
        tls.rpSels.defRasterSamples = Sel("defaultRasterSampleCount");
        tls.rpSels.ready = true;
    }
    const auto &rs = tls.rpSels;
    // Batch all guest ObjC descriptor reads under a single x18 sync pair
    // instead of ~70 SyncCurrentGuestX18() calls per render pass.
    hm::probe::SyncCurrentGuestX18();
    void *color0Tex = nullptr;
    void *color0ResolveTex = nullptr;
    if (void *atts = MsgFast<void *>(msgSend, desc, rs.colorAttachments)) {
        static thread_local void *t_peekAttsCls = nullptr;
        static thread_local bool t_peekSupported = false;
        void *attsCls = MsgFast<void *>(msgSend, atts, rs.cls);
        if (__builtin_expect(attsCls != t_peekAttsCls, 0)) {
            t_peekAttsCls = attsCls;
            t_peekSupported = MsgFast<bool>(msgSend, atts, rs.respondsToSel, rs.descAtIdx);
        }
        void *selAtIdx = t_peekSupported ? rs.descAtIdx : rs.objAtIdx;
        for (uint64_t i = 0; i < 8; ++i) {
            void *c = MsgFast<void *>(msgSend, atts, selAtIdx, i);
            if (!c) continue;
            void *tex = MsgFast<void *>(msgSend, c, rs.texture);
            const uint64_t th = HandleOf(tex);
            if (!th) continue;
            if (i == 0) color0Tex = tex;
            info.colors[i].base.texture = th;
            info.colors[i].base.level = MsgFast<uint64_t>(msgSend, c, rs.level);
            info.colors[i].base.slice = MsgFast<uint64_t>(msgSend, c, rs.slice);
            info.colors[i].base.depth_plane = MsgFast<uint64_t>(msgSend, c, rs.depthPlane);
            info.colors[i].base.load_action = MsgFast<uint64_t>(msgSend, c, rs.loadAction);
            info.colors[i].base.store_action = MsgFast<uint64_t>(msgSend, c, rs.storeAction);
            const MTLClearColor cc = MsgFast<MTLClearColor>(msgSend, c, rs.clearColor);
            info.colors[i].base.clear_red = cc.red;
            info.colors[i].base.clear_green = cc.green;
            info.colors[i].base.clear_blue = cc.blue;
            info.colors[i].base.clear_alpha = cc.alpha;
            hm_gpu_cb_note_texture_write(cbHandle, th);
            if (void *rt = MsgFast<void *>(msgSend, c, rs.resolveTexture)) {
                if (i == 0) color0ResolveTex = rt;
                const uint64_t rth = HandleOf(rt);
                info.colors[i].resolve_texture = rth;
                info.colors[i].resolve_level = MsgFast<uint64_t>(msgSend, c, rs.resolveLevel);
                info.colors[i].resolve_slice = MsgFast<uint64_t>(msgSend, c, rs.resolveSlice);
                info.colors[i].resolve_depth_plane = MsgFast<uint64_t>(msgSend, c, rs.resolveDepthPlane);
                if (rth) hm_gpu_cb_note_texture_write(cbHandle, rth);
            }
        }
    }
    if (void *da = MsgFast<void *>(msgSend, desc, rs.depthAttachment)) {
        if (uint64_t th = HandleOf(MsgFast<void *>(msgSend, da, rs.texture))) {
            info.depth.texture = th;
            info.depth.level = MsgFast<uint64_t>(msgSend, da, rs.level);
            info.depth.slice = MsgFast<uint64_t>(msgSend, da, rs.slice);
            info.depth.depth_plane = MsgFast<uint64_t>(msgSend, da, rs.depthPlane);
            info.depth.load_action = MsgFast<uint64_t>(msgSend, da, rs.loadAction);
            info.depth.store_action = MsgFast<uint64_t>(msgSend, da, rs.storeAction);
            info.depth.clear_depth = MsgFast<double>(msgSend, da, rs.clearDepth);
            if (uint64_t rth = HandleOf(MsgFast<void *>(msgSend, da, rs.resolveTexture))) {
                info.depth.resolve_texture = rth;
                info.depth.resolve_level = MsgFast<uint64_t>(msgSend, da, rs.resolveLevel);
                info.depth.resolve_slice = MsgFast<uint64_t>(msgSend, da, rs.resolveSlice);
                info.depth.resolve_depth_plane = MsgFast<uint64_t>(msgSend, da, rs.resolveDepthPlane);
            }
        }
    }
    if (void *sa = MsgFast<void *>(msgSend, desc, rs.stencilAttachment)) {
        if (uint64_t th = HandleOf(MsgFast<void *>(msgSend, sa, rs.texture))) {
            info.stencil.texture = th;
            info.stencil.level = MsgFast<uint64_t>(msgSend, sa, rs.level);
            info.stencil.slice = MsgFast<uint64_t>(msgSend, sa, rs.slice);
            info.stencil.depth_plane = MsgFast<uint64_t>(msgSend, sa, rs.depthPlane);
            info.stencil.load_action = MsgFast<uint64_t>(msgSend, sa, rs.loadAction);
            info.stencil.store_action = MsgFast<uint64_t>(msgSend, sa, rs.storeAction);
            info.stencil.clear_stencil = MsgFast<uint32_t>(msgSend, sa, rs.clearStencil);
            if (uint64_t rth = HandleOf(MsgFast<void *>(msgSend, sa, rs.resolveTexture))) {
                info.stencil.resolve_texture = rth;
                info.stencil.resolve_level = MsgFast<uint64_t>(msgSend, sa, rs.resolveLevel);
                info.stencil.resolve_slice = MsgFast<uint64_t>(msgSend, sa, rs.resolveSlice);
                info.stencil.resolve_depth_plane = MsgFast<uint64_t>(msgSend, sa, rs.resolveDepthPlane);
            }
        }
    }
    info.render_target_array_length = MsgFast<uint64_t>(msgSend, desc, rs.rtArrayLength);
    info.render_target_width = MsgFast<uint64_t>(msgSend, desc, rs.rtWidth);
    info.render_target_height = MsgFast<uint64_t>(msgSend, desc, rs.rtHeight);
    const uint64_t reqDefSamples = MsgFast<uint64_t>(msgSend, desc, rs.defRasterSamples);
    hm::probe::SyncCurrentGuestX18();
    info.default_raster_sample_count = reqDefSamples
        ? ResolveEffectiveSampleCount(0, reqDefSamples)
        : 0;

    RenderGeometry targetGeom {};
    if (__builtin_expect((color0Tex != nullptr || color0ResolveTex != nullptr) && R().layerTarget.texture != nullptr, 0)) {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        if (color0Tex) {
            auto texIt = R().handles.find(color0Tex);
            if (texIt != R().handles.end()) targetGeom = texIt->second.geometry;
        }
        if ((targetGeom.width == 0 || targetGeom.height == 0) && color0ResolveTex) {
            auto resIt = R().handles.find(color0ResolveTex);
            if (resIt != R().handles.end()) targetGeom = resIt->second.geometry;
        }
    }
    // Expand logical renderTargetWidth/Height to physical target dimensions so Vulkan renderArea
    // never clips scaled standalone CARenderer output.
    if (targetGeom.width && targetGeom.height) {
        if (info.render_target_width > 0 && info.render_target_width < targetGeom.width) {
            info.render_target_width = targetGeom.width;
        }
        if (info.render_target_height > 0 && info.render_target_height < targetGeom.height) {
            info.render_target_height = targetGeom.height;
        }
    }
    // Preserve untouched pixels on partial dirty-rect CARenderer passes.
    if (__builtin_expect(t_activePartialTarget != nullptr &&
            (color0Tex == t_activePartialTarget || color0ResolveTex == t_activePartialTarget) &&
            info.colors[0].base.load_action == 0 /* MTLLoadActionDontCare */, 0)) {
        info.colors[0].base.load_action = 1 /* MTLLoadActionLoad */;
    }

    uint64_t encH = 0;
    {
        ScopedBbTimer rustTimer(curPid, g_bbEncRustUs);
        encH = hm_metal_objc_command_buffer_render_encoder_ex(cbHandle, &info);
    }
    if (!encH) {
        static std::atomic<uint32_t> s_encFails {0};
        if (s_encFails.fetch_add(1, std::memory_order_relaxed) < 16) {
            const char *err = hm_metal_objc_last_error() ? hm_metal_objc_last_error() : "";
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "CBRenderEncoder FAILED pid=%{public}u color0=%{public}llu err=%{public}s",
                curPid, (unsigned long long)info.colors[0].base.texture, err);
        }
        return nullptr;
    }
    RecordGpuPidPass(curPid);
    void *facade = MakeFacade(FacadeKind::RenderEncoder, encH, self);
    if (facade) {
        if (targetGeom.width && targetGeom.height) {
            std::lock_guard<std::mutex> lock(R().handleMutex);
            if (auto encIt = R().handles.find(facade); encIt != R().handles.end()) {
                encIt->second.geometry = targetGeom;
            }
        }
        ResetTlsActiveEncoder(&R(), facade, encH, targetGeom);
        if (__builtin_expect(HasAnyGlassFast(), 0)) {
            void *queueObj = CommonParent(self, nullptr);
            void *devObj = queueObj ? CommonParent(queueObj, nullptr) : R().defaultDevice;
            if (!devObj) devObj = R().defaultDevice;
            const uint64_t targetTexH = info.colors[0].resolve_texture
                ? info.colors[0].resolve_texture : info.colors[0].base.texture;
            hm_gpu_encoder_begin(reinterpret_cast<uintptr_t>(facade), curPid,
                HandleOf(devObj), HandleOf(queueObj), cbHandle, targetTexH, &info);
            t_activeEnc.glassTracked = true;
        }
    }
    return Autorelease(facade);
}

void EncSetPipeline(void *self, void *, void *pipe) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbSetUs);
    const uint64_t eh = HandleOf(self);
    const uint64_t ph = HandleOf(pipe);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasPipeline && t_activeEnc.pipeline == ph) return;
        t_activeEnc.hasPipeline = true;
        t_activeEnc.pipeline = ph;
    }
    hm_metal_objc_encoder_set_pipeline(eh, ph);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_pipeline(reinterpret_cast<uintptr_t>(self), ph);
    }
}
void EncSetViewport(void *self, void *, MTLViewport v) {
    const uint64_t eh = HandleOf(self);
    const bool tlsHit = MatchTlsActiveEncoder(self, eh);
    RenderGeometry geometry {};
    if (tlsHit) {
        geometry = t_activeEnc.geometry;
    } else if (__builtin_expect(R().layerTarget.texture != nullptr, 0)) {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto found = R().handles.find(self);
        if (found != R().handles.end()) geometry = found->second.geometry;
    }
    if (geometry.width && geometry.height &&
            (geometry.scaleX > 1.01 || geometry.scaleY > 1.01)) {
        const double logicalW = static_cast<double>(geometry.width) / geometry.scaleX;
        const double logicalH = static_cast<double>(geometry.height) / geometry.scaleY;
        // Only scale logical-point viewports; do not double-scale viewports already in physical pixels.
        if (v.originX + v.width <= logicalW + 2.0 && v.originY + v.height <= logicalH + 2.0) {
            v.originX *= geometry.scaleX;
            v.originY *= geometry.scaleY;
            v.width *= geometry.scaleX;
            v.height *= geometry.scaleY;
            if (v.originX == 0.0 && v.originY == 0.0) {
                if (v.width < geometry.width &&
                        geometry.width - v.width <= geometry.scaleX) {
                    v.width = geometry.width;
                }
                if (v.height < geometry.height &&
                        geometry.height - v.height <= geometry.scaleY) {
                    v.height = geometry.height;
                }
            }
        }
    }
    if (tlsHit) {
        if (t_activeEnc.hasViewport &&
            t_activeEnc.viewport.originX == v.originX &&
            t_activeEnc.viewport.originY == v.originY &&
            t_activeEnc.viewport.width == v.width &&
            t_activeEnc.viewport.height == v.height &&
            t_activeEnc.viewport.znear == v.znear &&
            t_activeEnc.viewport.zfar == v.zfar) {
            return;
        }
        t_activeEnc.hasViewport = true;
        t_activeEnc.viewport = v;
    }
    hm_metal_objc_encoder_set_viewport(eh, v.originX, v.originY, v.width, v.height, v.znear, v.zfar);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_viewport(reinterpret_cast<uintptr_t>(self),
            v.originX, v.originY, v.width, v.height, v.znear, v.zfar);
    }
}
void EncSetViewports(void *self, void *, const MTLViewport *vps, uint64_t count) {
    if (vps && count > 0) EncSetViewport(self, nullptr, vps[0]);
}
void EncSetScissor(void *self, void *, MTLScissorRect r) {
    const uint64_t eh = HandleOf(self);
    const bool tlsHit = MatchTlsActiveEncoder(self, eh);
    RenderGeometry geometry {};
    if (tlsHit) {
        geometry = t_activeEnc.geometry;
    } else if (__builtin_expect(R().layerTarget.texture != nullptr, 0)) {
        std::lock_guard<std::mutex> lock(R().handleMutex);
        auto found = R().handles.find(self);
        if (found != R().handles.end()) geometry = found->second.geometry;
    }
    if (geometry.width && geometry.height) {
        if (geometry.scaleX > 1.01 || geometry.scaleY > 1.01) {
            const double logicalW = static_cast<double>(geometry.width) / geometry.scaleX;
            const double logicalH = static_cast<double>(geometry.height) / geometry.scaleY;
            if (double(r.x) + double(r.width) <= logicalW + 2.0 &&
                    double(r.y) + double(r.height) <= logicalH + 2.0) {
                const auto clip = [](double value, uint32_t extent) {
                    return std::max(0.0, std::min(value, static_cast<double>(extent)));
                };
                const double x = clip(std::floor(r.x * geometry.scaleX), geometry.width);
                const double y = clip(std::floor(r.y * geometry.scaleY), geometry.height);
                double right = clip(std::ceil((double(r.x) + r.width) * geometry.scaleX), geometry.width);
                double bottom = clip(std::ceil((double(r.y) + r.height) * geometry.scaleY), geometry.height);
                // Snap full-extent logical scissors to full physical extent so fractional
                // logical dimensions (e.g. 1274 / 3.0) never clip 1-2px along the right/bottom edge.
                if (r.x == 0 && right < geometry.width &&
                        (static_cast<double>(geometry.width) - right) <= geometry.scaleX) {
                    right = geometry.width;
                }
                if (r.y == 0 && bottom < geometry.height &&
                        (static_cast<double>(geometry.height) - bottom) <= geometry.scaleY) {
                    bottom = geometry.height;
                }
                r = {
                    static_cast<uint64_t>(x),
                    static_cast<uint64_t>(y),
                    static_cast<uint64_t>(std::max(0.0, right - x)),
                    static_cast<uint64_t>(std::max(0.0, bottom - y)),
                };
            }
        }
        // Clamp scissor strictly within target bounds for Vulkan validity.
        if (r.x > geometry.width) r.x = geometry.width;
        if (r.y > geometry.height) r.y = geometry.height;
        if (r.width > geometry.width - r.x) r.width = geometry.width - r.x;
        if (r.height > geometry.height - r.y) r.height = geometry.height - r.y;
    }
    if (tlsHit) {
        if (t_activeEnc.hasScissor &&
            t_activeEnc.scissor.x == r.x &&
            t_activeEnc.scissor.y == r.y &&
            t_activeEnc.scissor.width == r.width &&
            t_activeEnc.scissor.height == r.height) {
            return;
        }
        t_activeEnc.hasScissor = true;
        t_activeEnc.scissor = r;
    }
    hm_metal_objc_encoder_set_scissor(eh, r.x, r.y, r.width, r.height);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_scissor(reinterpret_cast<uintptr_t>(self), r.x, r.y, r.width, r.height);
    }
}
void EncSetScissorRects(void *self, void *, const MTLScissorRect *rects, uint64_t count) {
    if (rects && count > 0) EncSetScissor(self, nullptr, rects[0]);
}
void EncSetVertexBuffer(void *self, void *, void *buf, uint64_t off, uint64_t idx) {
    const uint32_t curPid = CurrentPid();
    ScopedBbTimer bbTimer(curPid, g_bbSetUs);
    const uint64_t bh = HandleOfSynced(buf);
    static std::atomic<uint32_t> s_vbLogs {0};
    if (__builtin_expect(curPid > 50 && s_vbLogs.load(std::memory_order_relaxed) < 12, 0)) {
        if (s_vbLogs.fetch_add(1, std::memory_order_relaxed) < 12) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
                "AppSetVertexBuf pid=%{public}u idx=%{public}llu off=%{public}llu bh=%{public}llu",
                curPid, (unsigned long long)idx, (unsigned long long)off, (unsigned long long)bh);
        }
    }
    hm_metal_objc_encoder_set_buffer(HandleOf(self), bh, off, idx, 0);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_buffer(reinterpret_cast<uintptr_t>(self), 0, static_cast<size_t>(idx), bh, off);
    }
}
void EncSetFragmentBuffer(void *self, void *, void *buf, uint64_t off, uint64_t idx) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbSetUs);
    const uint64_t bh = HandleOfSynced(buf);
    hm_metal_objc_encoder_set_buffer(HandleOf(self), bh, off, idx, 1);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_buffer(reinterpret_cast<uintptr_t>(self), 1, static_cast<size_t>(idx), bh, off);
    }
}
void EncSetVertexBuffers(void *self, void *, void **bufs, const uint64_t *offs, NSRange r) {
    const uint64_t eh = HandleOf(self);
    const bool trackGlass = HasAnyGlassFast();
    for (uint64_t i = 0; i < r.length; ++i) {
        const uint64_t bh = HandleOfSynced(bufs ? bufs[i] : nullptr);
        const uint64_t off = offs ? offs[i] : 0;
        hm_metal_objc_encoder_set_buffer(eh, bh, off, r.location + i, 0);
        if (__builtin_expect(trackGlass, 0)) {
            hm_gpu_encoder_set_buffer(reinterpret_cast<uintptr_t>(self), 0, static_cast<size_t>(r.location + i), bh, off);
        }
    }
}
void EncSetFragmentBuffers(void *self, void *, void **bufs, const uint64_t *offs, NSRange r) {
    const uint64_t eh = HandleOf(self);
    const bool trackGlass = HasAnyGlassFast();
    for (uint64_t i = 0; i < r.length; ++i) {
        const uint64_t bh = HandleOfSynced(bufs ? bufs[i] : nullptr);
        const uint64_t off = offs ? offs[i] : 0;
        hm_metal_objc_encoder_set_buffer(eh, bh, off, r.location + i, 1);
        if (__builtin_expect(trackGlass, 0)) {
            hm_gpu_encoder_set_buffer(reinterpret_cast<uintptr_t>(self), 1, static_cast<size_t>(r.location + i), bh, off);
        }
    }
}
void EncSetVertexBufOff(void *self, void *, uint64_t off, uint64_t idx) {
    hm_metal_objc_encoder_set_buffer_offset(HandleOf(self), off, idx, 0);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_buffer_offset(reinterpret_cast<uintptr_t>(self), 0, static_cast<size_t>(idx), off);
    }
}
void EncSetFragmentBufOff(void *self, void *, uint64_t off, uint64_t idx) {
    hm_metal_objc_encoder_set_buffer_offset(HandleOf(self), off, idx, 1);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_buffer_offset(reinterpret_cast<uintptr_t>(self), 1, static_cast<size_t>(idx), off);
    }
}
void EncSetVertexBytes(void *self, void *, const void *bytes, uint64_t len, uint64_t idx) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbSetUs);
    const auto *p = reinterpret_cast<const uint8_t *>(bytes);
    hm_metal_objc_encoder_set_bytes(HandleOf(self), p, len, idx, 0);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_bytes(reinterpret_cast<uintptr_t>(self), 0, static_cast<size_t>(idx), p, static_cast<size_t>(len));
    }
}
void EncSetVertexBufferStride(void *self, void *, void *buf, uint64_t off, uint64_t /*stride*/, uint64_t idx) {
    EncSetVertexBuffer(self, nullptr, buf, off, idx);
}
void EncSetVertexBuffersStride(void *self, void *, void **bufs, const uint64_t *offs, const uint64_t * /*strides*/, NSRange r) {
    EncSetVertexBuffers(self, nullptr, bufs, offs, r);
}
void EncSetVertexBufOffStride(void *self, void *, uint64_t off, uint64_t /*stride*/, uint64_t idx) {
    EncSetVertexBufOff(self, nullptr, off, idx);
}
void EncSetVertexBytesStride(void *self, void *, const void *bytes, uint64_t len, uint64_t /*stride*/, uint64_t idx) {
    EncSetVertexBytes(self, nullptr, bytes, len, idx);
}
void EncSetFragmentBytes(void *self, void *, const void *bytes, uint64_t len, uint64_t idx) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbSetUs);
    const auto *p = reinterpret_cast<const uint8_t *>(bytes);
    hm_metal_objc_encoder_set_bytes(HandleOf(self), p, len, idx, 1);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_bytes(reinterpret_cast<uintptr_t>(self), 1, static_cast<size_t>(idx), p, static_cast<size_t>(len));
    }
}
void EncSetVertexTex(void *self, void *, void *tex, uint64_t idx) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbSetUs);
    const uint64_t eh = HandleOf(self);
    uint64_t th = 0;
    FacadeKind tk = FacadeKind::Count;
    bool hasNoCopy = false;
    if (LookupHandle(tex, th, tk, &hasNoCopy) && hasNoCopy) {
        SyncNoCopyIfNeeded(tex, true);
    }
    if (!hasNoCopy && idx < 16 && MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.vTexSet[idx] && t_activeEnc.vTex[idx] == th) return;
        t_activeEnc.vTexSet[idx] = true;
        t_activeEnc.vTex[idx] = th;
    } else if (idx < 16 && MatchTlsActiveEncoder(self, eh)) {
        t_activeEnc.vTexSet[idx] = false;
    }
    hm_metal_objc_encoder_set_vertex_texture(eh, th, idx);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_texture(reinterpret_cast<uintptr_t>(self), 0, static_cast<size_t>(idx), th);
    }
}
void EncSetFragmentTex(void *self, void *, void *tex, uint64_t idx) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbSetUs);
    const uint64_t eh = HandleOf(self);
    uint64_t th = 0;
    FacadeKind tk = FacadeKind::Count;
    bool hasNoCopy = false;
    if (LookupHandle(tex, th, tk, &hasNoCopy) && hasNoCopy) {
        SyncNoCopyIfNeeded(tex, true);
    }
    if (!hasNoCopy && idx < 16 && MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.fTexSet[idx] && t_activeEnc.fTex[idx] == th) return;
        t_activeEnc.fTexSet[idx] = true;
        t_activeEnc.fTex[idx] = th;
    } else if (idx < 16 && MatchTlsActiveEncoder(self, eh)) {
        t_activeEnc.fTexSet[idx] = false;
    }
    hm_metal_objc_encoder_set_fragment_texture(eh, th, idx);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_texture(reinterpret_cast<uintptr_t>(self), 1, static_cast<size_t>(idx), th);
    }
}
void EncSetVertexTexs(void *self, void *, void **texs, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i)
        EncSetVertexTex(self, nullptr, texs ? texs[i] : nullptr, r.location + i);
}
void EncSetFragmentTexs(void *self, void *, void **texs, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i)
        EncSetFragmentTex(self, nullptr, texs ? texs[i] : nullptr, r.location + i);
}
void EncSetVertexSamp(void *self, void *, void *samp, uint64_t idx) {
    const uint64_t eh = HandleOf(self);
    const uint64_t sh = HandleOf(samp);
    if (idx < 16 && MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.vSampSet[idx] && t_activeEnc.vSamp[idx] == sh) return;
        t_activeEnc.vSampSet[idx] = true;
        t_activeEnc.vSamp[idx] = sh;
    }
    hm_metal_objc_encoder_set_vertex_sampler(eh, sh, idx);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_sampler(reinterpret_cast<uintptr_t>(self), 0, static_cast<size_t>(idx), sh);
    }
}
void EncSetFragmentSamp(void *self, void *, void *samp, uint64_t idx) {
    const uint64_t eh = HandleOf(self);
    const uint64_t sh = HandleOf(samp);
    if (idx < 16 && MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.fSampSet[idx] && t_activeEnc.fSamp[idx] == sh) return;
        t_activeEnc.fSampSet[idx] = true;
        t_activeEnc.fSamp[idx] = sh;
    }
    hm_metal_objc_encoder_set_fragment_sampler(eh, sh, idx);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_sampler(reinterpret_cast<uintptr_t>(self), 1, static_cast<size_t>(idx), sh);
    }
}
void EncSetVertexSamps(void *self, void *, void **samps, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i)
        EncSetVertexSamp(self, nullptr, samps ? samps[i] : nullptr, r.location + i);
}
void EncSetFragmentSamps(void *self, void *, void **samps, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i)
        EncSetFragmentSamp(self, nullptr, samps ? samps[i] : nullptr, r.location + i);
}
void EncSetVertexSampLod(void *s, void *, void *samp, float, float, uint64_t idx) { EncSetVertexSamp(s, nullptr, samp, idx); }
void EncSetFragmentSampLod(void *s, void *, void *samp, float, float, uint64_t idx) { EncSetFragmentSamp(s, nullptr, samp, idx); }
void EncSetDepthStencil(void *self, void *, void *ds) {
    const uint64_t eh = HandleOf(self);
    const uint64_t dh = HandleOf(ds);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasDepthStencil && t_activeEnc.depthStencil == dh) return;
        t_activeEnc.hasDepthStencil = true;
        t_activeEnc.depthStencil = dh;
    }
    hm_metal_objc_encoder_set_depth_stencil_state(eh, dh);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_depth_stencil(reinterpret_cast<uintptr_t>(self), dh);
    }
}
void EncSetStencilRef(void *self, void *, uint32_t v) {
    const uint64_t eh = HandleOf(self);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasStencilRef && t_activeEnc.stencilFront == v && t_activeEnc.stencilBack == v) return;
        t_activeEnc.hasStencilRef = true;
        t_activeEnc.stencilFront = v;
        t_activeEnc.stencilBack = v;
    }
    hm_metal_objc_encoder_set_stencil_reference_value(eh, v);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_stencil_ref(reinterpret_cast<uintptr_t>(self), v, v);
    }
}
void EncSetStencilRefFB(void *self, void *, uint32_t f, uint32_t b) {
    const uint64_t eh = HandleOf(self);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasStencilRef && t_activeEnc.stencilFront == f && t_activeEnc.stencilBack == b) return;
        t_activeEnc.hasStencilRef = true;
        t_activeEnc.stencilFront = f;
        t_activeEnc.stencilBack = b;
    }
    hm_metal_objc_encoder_set_stencil_reference_values(eh, f, b);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_stencil_ref(reinterpret_cast<uintptr_t>(self), f, b);
    }
}
void EncSetCullMode(void *self, void *, uint64_t m) {
    const uint64_t eh = HandleOf(self);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasCullMode && t_activeEnc.cullMode == m) return;
        t_activeEnc.hasCullMode = true;
        t_activeEnc.cullMode = m;
    }
    hm_metal_objc_encoder_set_cull_mode(eh, m);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_cull_mode(reinterpret_cast<uintptr_t>(self), m);
    }
}
void EncSetFrontFace(void *self, void *, uint64_t w) {
    const uint64_t eh = HandleOf(self);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasFrontFace && t_activeEnc.frontFace == w) return;
        t_activeEnc.hasFrontFace = true;
        t_activeEnc.frontFace = w;
    }
    hm_metal_objc_encoder_set_front_facing_winding(eh, w);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_front_face(reinterpret_cast<uintptr_t>(self), w);
    }
}
void EncSetTriFill(void *self, void *, uint64_t m) {
    const uint64_t eh = HandleOf(self);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasTriFill && t_activeEnc.triFill == m) return;
        t_activeEnc.hasTriFill = true;
        t_activeEnc.triFill = m;
    }
    hm_metal_objc_encoder_set_triangle_fill_mode(eh, m);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_triangle_fill(reinterpret_cast<uintptr_t>(self), m);
    }
}
void EncSetDepthClip(void *self, void *, uint64_t m) {
    const uint64_t eh = HandleOf(self);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasDepthClip && t_activeEnc.depthClip == m) return;
        t_activeEnc.hasDepthClip = true;
        t_activeEnc.depthClip = m;
    }
    hm_metal_objc_encoder_set_depth_clip_mode(eh, m);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_depth_clip(reinterpret_cast<uintptr_t>(self), m);
    }
}
void EncSetBlendColor(void *self, void *, float r, float g, float b, float a) {
    const uint64_t eh = HandleOf(self);
    if (MatchTlsActiveEncoder(self, eh)) {
        if (t_activeEnc.hasBlendColor && t_activeEnc.blendR == r && t_activeEnc.blendG == g &&
            t_activeEnc.blendB == b && t_activeEnc.blendA == a) {
            return;
        }
        t_activeEnc.hasBlendColor = true;
        t_activeEnc.blendR = r; t_activeEnc.blendG = g; t_activeEnc.blendB = b; t_activeEnc.blendA = a;
    }
    hm_metal_objc_encoder_set_blend_color(eh, r, g, b, a);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        hm_gpu_encoder_set_blend_color(reinterpret_cast<uintptr_t>(self), r, g, b, a);
    }
}
void EncSetColorStore(void *self, void *, uint64_t a, uint64_t i) { hm_metal_objc_encoder_set_color_store_action(HandleOf(self), a, i); }
void EncSetDepthStore(void *self, void *, uint64_t a) { hm_metal_objc_encoder_set_depth_store_action(HandleOf(self), a); }
void EncSetStencilStore(void *self, void *, uint64_t a) { hm_metal_objc_encoder_set_stencil_store_action(HandleOf(self), a); }

bool TryBindDummyMissingVertexBuffer(uint64_t eh, const char *err) {
    if (!err) return false;
    const char *p = std::strstr(err, "UnboundVertexBuffer");
    if (!p) return false;
    const char *idxPos = std::strstr(p, "index:");
    if (!idxPos) return false;
    idxPos += 6;
    while (*idxPos == ' ') ++idxPos;
    char *end = nullptr;
    const unsigned long slot = std::strtoul(idxPos, &end, 10);
    if (end == idxPos || slot > 30) return false;
    static std::atomic<uint64_t> s_dummyZeroBuf {0};
    uint64_t dummy = s_dummyZeroBuf.load(std::memory_order_acquire);
    if (!dummy) {
        static std::mutex s_dummyMu;
        std::lock_guard<std::mutex> lock(s_dummyMu);
        dummy = s_dummyZeroBuf.load(std::memory_order_acquire);
        if (!dummy) {
            const uint64_t dev = hm_metal_objc_get_shared_device();
            if (dev) {
                std::vector<uint8_t> zeros(65536, 0);
                dummy = hm_metal_objc_device_new_buffer(dev, zeros.data(), zeros.size(), 0);
                s_dummyZeroBuf.store(dummy, std::memory_order_release);
            }
        }
    }
    if (!dummy) return false;
    static std::atomic<uint32_t> s_dummyLogs {0};
    if (s_dummyLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "Auto-bound 64KB zero dummy vertex buffer slot=%{public}lu pid=%{public}u",
            slot, CurrentPid());
    }
    return hm_metal_objc_encoder_set_buffer(eh, dummy, 0, slot, 0) == 0;
}

void EncDrawBaseInst(void *self, void *, uint64_t prim, uint64_t start, uint64_t count, uint64_t inst, uint64_t baseInst) {
    const uint32_t curPid = CurrentPid();
    ScopedBbTimer bbTimer(curPid, g_bbDrawUs);
    RecordGpuPidDraw(curPid);
    uint64_t eh = HandleOf(self);
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        const HmGpuDrawAction act = hm_gpu_encoder_before_draw(reinterpret_cast<uintptr_t>(self), eh);
        if (act.skip_draw) return;
        if (act.swapped) {
            ApplyEncoderSwap(self, act);
            eh = act.new_enc_handle;
            if (!eh) return;
        }
    }
    for (int attempt = 0; attempt < 5; ++attempt) {
        if (hm_metal_objc_encoder_draw(eh, prim, start, count, inst, baseInst) == 0) return;
        const char *err = hm_metal_objc_last_error() ? hm_metal_objc_last_error() : "";
        if (attempt < 4 && TryBindDummyMissingVertexBuffer(eh, err)) continue;
        static std::atomic<uint32_t> s_drawFails {0};
        if (s_drawFails.fetch_add(1, std::memory_order_relaxed) < 16) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "EncDraw FAILED pid=%{public}u err=%{public}s", CurrentPid(), err);
        }
        return;
    }
}
void EncDrawInst(void *s, void *, uint64_t p, uint64_t st, uint64_t c, uint64_t i) { EncDrawBaseInst(s, nullptr, p, st, c, i, 0); }
void EncDraw(void *s, void *, uint64_t p, uint64_t st, uint64_t c) { EncDrawBaseInst(s, nullptr, p, st, c, 1, 0); }

void EncDrawIdxBase(void *self, void *, uint64_t prim, uint64_t count, uint64_t idxType,
    void *idxBuf, uint64_t idxOff, uint64_t inst, int64_t baseVtx, uint64_t baseInst)
{
    const uint32_t curPid = CurrentPid();
    ScopedBbTimer bbTimer(curPid, g_bbDrawUs);
    RecordGpuPidDraw(curPid);
    uint64_t eh = HandleOf(self);
    const uint64_t ib = HandleOfSynced(idxBuf);
    if (!ib) return;
    if (__builtin_expect(HasAnyGlassFast(), 0)) {
        const HmGpuDrawAction act = hm_gpu_encoder_before_draw(reinterpret_cast<uintptr_t>(self), eh);
        if (act.skip_draw) return;
        if (act.swapped) {
            ApplyEncoderSwap(self, act);
            eh = act.new_enc_handle;
            if (!eh) return;
        }
    }
    for (int attempt = 0; attempt < 5; ++attempt) {
        if (hm_metal_objc_encoder_draw_indexed(eh, prim, count, idxType, ib, idxOff, inst, baseVtx, baseInst) == 0) return;
        const char *err = hm_metal_objc_last_error() ? hm_metal_objc_last_error() : "";
        if (attempt < 4 && TryBindDummyMissingVertexBuffer(eh, err)) continue;
        static std::atomic<uint32_t> s_drawIdxFails {0};
        if (s_drawIdxFails.fetch_add(1, std::memory_order_relaxed) < 16) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "EncDrawIndexed FAILED pid=%{public}u err=%{public}s", CurrentPid(), err);
        }
        return;
    }
}
void EncDrawIdxInst(void *s, void *, uint64_t p, uint64_t c, uint64_t t, void *b, uint64_t o, uint64_t i) {
    EncDrawIdxBase(s, nullptr, p, c, t, b, o, i, 0, 0);
}
void EncDrawIdx(void *s, void *, uint64_t p, uint64_t c, uint64_t t, void *b, uint64_t o) {
    EncDrawIdxBase(s, nullptr, p, c, t, b, o, 1, 0, 0);
}

void EncEnd(void *self, void *) {
    ScopedBbTimer bbTimer(CurrentPid(), g_bbEndUs);
    const uint64_t h = TakeHandle(self, FacadeKind::RenderEncoder);
    const bool wasGlassTracked = (t_activeEnc.encObj == self && t_activeEnc.glassTracked);
    ClearTlsActiveEncoder(self);
    if (h) {
        bool endedByGlass = false;
        if (__builtin_expect(HasAnyGlassFast() || wasGlassTracked, 0)) {
            const HmGpuDrawAction act = hm_gpu_encoder_end(reinterpret_cast<uintptr_t>(self), h);
            if (act.swapped) {
                ApplyEncoderSwap(self, act);
                endedByGlass = true;
            }
        }
        if (!endedByGlass) {
            hm_metal_objc_encoder_end(h);
        }
    }
}

// ============================================================================
// MTLBlitCommandEncoder & MTLComputeCommandEncoder
// ============================================================================
void *CBBlitEncoder(void *self, void *) {
    return Autorelease(MakeFacade(FacadeKind::BlitEncoder, hm_metal_objc_command_buffer_blit_encoder(HandleOf(self)), self));
}
void *CBBlitEncoderDesc(void *self, void *, void *) { return CBBlitEncoder(self, nullptr); }

void BlitBufToBuf(void *s, void *, void *src, uint64_t so, void *dst, uint64_t doff, uint64_t sz) {
    hm_metal_objc_blit_copy_buffer_to_buffer(HandleOf(s), HandleOfSynced(src), so, HandleOf(dst), doff, sz);
}
void BlitBufToTex(void *s, void *, void *src, uint64_t so, uint64_t bpr, uint64_t bpi, MTLSize sz,
    void *dst, uint64_t slc, uint64_t lvl, MTLOrigin orig)
{
    const uint64_t srcH = HandleOfSynced(src);
    const uint64_t dstH = HandleOf(dst);
    if (sz.width == 2 && sz.height == 2) {
        const uint64_t slen = hm_metal_objc_buffer_length(srcH);
        const auto *base = reinterpret_cast<const uint8_t *>(hm_metal_objc_buffer_contents(srcH));
        if (base && so < slen) {
            const uint8_t gid = DetectGlassSentinelId(base + so, slen - so, sz.width, sz.height, bpr);
            if (gid != 0) {
                hm_gpu_texture_set_glass_id(dstH, gid);
                static std::atomic<uint32_t> s_blitSentLogs {0};
                if (s_blitSentLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                        "Detected 2x2 glass sentinel id=%{public}u via BlitBufToTex tex=%{public}llu pid=%{public}u",
                        (unsigned)gid, (unsigned long long)dstH, CurrentPid());
                }
            }
        }
    }
    hm_gpu_cb_note_texture_write(HandleOf(CommonParent(s, nullptr)), dstH);
    hm_metal_objc_blit_copy_buffer_to_texture(HandleOf(s), srcH, so, bpr, bpi,
        sz.width, sz.height, sz.depth, dstH, slc, lvl, orig.x, orig.y, orig.z);
}
void BlitBufToTexOpts(void *s, void *, void *src, uint64_t so, uint64_t bpr, uint64_t bpi, MTLSize sz,
    void *dst, uint64_t slc, uint64_t lvl, MTLOrigin orig, uint64_t)
{
    BlitBufToTex(s, nullptr, src, so, bpr, bpi, sz, dst, slc, lvl, orig);
}
void BlitTexToBuf(void *s, void *, void *src, uint64_t slc, uint64_t lvl, MTLOrigin orig, MTLSize sz,
    void *dst, uint64_t doff, uint64_t bpr, uint64_t bpi)
{
    hm_metal_objc_blit_copy_texture_to_buffer(HandleOf(s), HandleOfSynced(src), slc, lvl,
        orig.x, orig.y, orig.z, sz.width, sz.height, sz.depth, HandleOf(dst), doff, bpr, bpi);
}
void BlitTexToBufOpts(void *s, void *, void *src, uint64_t slc, uint64_t lvl, MTLOrigin orig, MTLSize sz,
    void *dst, uint64_t doff, uint64_t bpr, uint64_t bpi, uint64_t)
{
    BlitTexToBuf(s, nullptr, src, slc, lvl, orig, sz, dst, doff, bpr, bpi);
}
void BlitTexToTex(void *s, void *, void *src, uint64_t ss, uint64_t sl, MTLOrigin so, MTLSize sz,
    void *dst, uint64_t ds, uint64_t dl, MTLOrigin dorig)
{
    const uint64_t dstH = HandleOf(dst);
    hm_gpu_cb_note_texture_write(HandleOf(CommonParent(s, nullptr)), dstH);
    hm_metal_objc_blit_copy_texture_to_texture(HandleOf(s), HandleOfSynced(src), ss, sl,
        so.x, so.y, so.z, sz.width, sz.height, sz.depth, dstH, ds, dl, dorig.x, dorig.y, dorig.z);
}
void BlitTexWhole(void *s, void *, void *src, void *dst) {
    HmMetalTextureInfo info {};
    if (!GetTexInfo(src, info)) return;
    BlitTexToTex(s, nullptr, src, 0, 0, {0, 0, 0}, {info.width, info.height, std::max<uint64_t>(1, info.depth)},
        dst, 0, 0, {0, 0, 0});
}
void BlitTexSlices(void *s, void *, void *src, uint64_t srcSlice, uint64_t srcLevel,
    void *dst, uint64_t dstSlice, uint64_t dstLevel, uint64_t sliceCount, uint64_t levelCount)
{
    HmMetalTextureInfo info {};
    if (!GetTexInfo(src, info)) return;
    for (uint64_t l = 0; l < levelCount; ++l) {
        const uint64_t w = std::max<uint64_t>(1, info.width >> (srcLevel + l));
        const uint64_t h = std::max<uint64_t>(1, info.height >> (srcLevel + l));
        const uint64_t d = std::max<uint64_t>(1, info.depth >> (srcLevel + l));
        for (uint64_t sl = 0; sl < sliceCount; ++sl) {
            BlitTexToTex(s, nullptr, src, srcSlice + sl, srcLevel + l, {0, 0, 0}, {w, h, d},
                dst, dstSlice + sl, dstLevel + l, {0, 0, 0});
        }
    }
}
void BlitFillBuf(void *s, void *, void *buf, NSRange r, uint8_t val) {
    hm_metal_objc_blit_fill_buffer(HandleOf(s), HandleOf(buf), r.location, r.length, val);
}
void BlitGenMips(void *s, void *, void *tex) { hm_metal_objc_blit_generate_mipmaps(HandleOf(s), HandleOf(tex)); }
void BlitEnd(void *self, void *) {
    const uint64_t h = TakeHandle(self, FacadeKind::BlitEncoder);
    if (h) hm_metal_objc_blit_end(h);
}

void *CBComputeEncoderDT(void *self, void *, uint64_t dt) {
    return Autorelease(MakeFacade(FacadeKind::ComputeEncoder, hm_metal_objc_command_buffer_compute_encoder(HandleOf(self), dt), self));
}
void *CBComputeEncoder(void *self, void *) { return CBComputeEncoderDT(self, nullptr, 0); }
void *CBComputeEncoderDesc(void *self, void *, void *) { return CBComputeEncoderDT(self, nullptr, 0); }

uint64_t CompMaxThreads(void *s, void *) { return hm_metal_objc_compute_pipeline_max_total_threads(HandleOf(s)); }
uint64_t CompExecWidth(void *s, void *) { return hm_metal_objc_compute_pipeline_thread_execution_width(HandleOf(s)); }
uint64_t CompStaticTGMem(void *s, void *) { return hm_metal_objc_compute_pipeline_static_threadgroup_memory(HandleOf(s)); }

void CompSetPipeline(void *s, void *, void *p) { hm_metal_objc_compute_set_pipeline(HandleOf(s), HandleOf(p)); }
void CompSetBuffer(void *s, void *, void *b, uint64_t o, uint64_t i) { hm_metal_objc_compute_set_buffer(HandleOf(s), HandleOfSynced(b), o, i); }
void CompSetBuffers(void *s, void *, void **bs, const uint64_t *os, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i) CompSetBuffer(s, nullptr, bs ? bs[i] : nullptr, os ? os[i] : 0, r.location + i);
}
void CompSetBufOff(void *s, void *, uint64_t o, uint64_t i) { hm_metal_objc_compute_set_buffer_offset(HandleOf(s), o, i); }
void CompSetBytes(void *s, void *, const void *p, uint64_t l, uint64_t i) {
    hm_metal_objc_compute_set_bytes(HandleOf(s), reinterpret_cast<const uint8_t *>(p), l, i);
}
void CompSetTex(void *s, void *, void *t, uint64_t i) {
    const uint64_t th = HandleOfSynced(t);
    hm_gpu_cb_note_texture_write(HandleOf(CommonParent(s, nullptr)), th);
    hm_metal_objc_compute_set_texture(HandleOf(s), th, i);
}
void CompSetTexs(void *s, void *, void **ts, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i) CompSetTex(s, nullptr, ts ? ts[i] : nullptr, r.location + i);
}
void CompSetSamp(void *s, void *, void *sp, uint64_t i) { hm_metal_objc_compute_set_sampler(HandleOf(s), HandleOf(sp), i); }
void CompSetSamps(void *s, void *, void **sps, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i) CompSetSamp(s, nullptr, sps ? sps[i] : nullptr, r.location + i);
}
void CompSetTGMem(void *s, void *, uint64_t l, uint64_t i) { hm_metal_objc_compute_set_threadgroup_memory_length(HandleOf(s), l, i); }
void CompDispatchTG(void *s, void *, MTLSize g, MTLSize t) {
    hm_metal_objc_compute_dispatch_threadgroups(HandleOf(s), g.width, g.height, g.depth, t.width, t.height, t.depth);
}
void CompDispatchThreads(void *s, void *, MTLSize w, MTLSize t) {
    hm_metal_objc_compute_dispatch_threads(HandleOf(s), w.width, w.height, w.depth, t.width, t.height, t.depth);
}
void CompDispatchIndirect(void *s, void *, void *b, uint64_t o, MTLSize t) {
    hm_metal_objc_compute_dispatch_threadgroups_indirect(HandleOf(s), HandleOfSynced(b), o, t.width, t.height, t.depth);
}
void CompMemBarrier(void *s, void *, uint64_t sc) { hm_metal_objc_compute_memory_barrier_scope(HandleOf(s), sc); }
void CompEnd(void *self, void *) {
    const uint64_t h = TakeHandle(self, FacadeKind::ComputeEncoder);
    if (h) hm_metal_objc_compute_end(h);
}

// ============================================================================
// MTLArgumentEncoder & MTLIndirectCommandBuffer Facades
// ============================================================================
struct ArgEncoderState {
    void *device = nullptr;
    void *label = nullptr;
    void *argBuffer = nullptr;
    uint64_t argOffset = 0;
    uint64_t encodedLength = 256;
    uint64_t alignment = 8;
    std::vector<uint8_t> scratch;
};

struct IndirectCommandBufferState {
    void *device = nullptr;
    void *label = nullptr;
    uint64_t maxCommandCount = 0;
    uint64_t options = 0;
    uint64_t commandTypes = 0;
};

struct IndirectCommandSlotRef {
    void *icb = nullptr;
    uint64_t index = 0;
};

std::mutex gArgEncMutex;
std::unordered_map<void *, ArgEncoderState> gArgEncoders;
std::mutex gIcbMutex;
std::unordered_map<void *, IndirectCommandBufferState> gIcbStates;
std::unordered_map<void *, IndirectCommandSlotRef> gIcbCmdRefs;

void *MakeArgEncoderFacade(void *device, uint64_t encodedLen = 256, uint64_t align = 8) {
    void *cls = Cls("HMRealMetalArgumentEncoder");
    if (!cls) return nullptr;
    void *obj = Msg<void *>(cls, "alloc");
    if (!obj) return nullptr;
    ArgEncoderState st;
    st.device = device ? Msg<void *>(device, "retain") : nullptr;
    st.encodedLength = std::max<uint64_t>(64, encodedLen);
    st.alignment = std::max<uint64_t>(8, align);
    st.scratch.resize(static_cast<size_t>(std::min<uint64_t>(st.encodedLength, 4096)), 0);
    {
        std::lock_guard<std::mutex> l(gArgEncMutex);
        gArgEncoders[obj] = std::move(st);
    }
    return obj;
}

void *DeviceNewArgEncoderWithArguments(void *self, void *, void *argsArr) {
    uint64_t count = argsArr ? Msg<uint64_t>(argsArr, "count") : 0;
    uint64_t encodedLen = std::max<uint64_t>(256, count * 16ULL);
    return MakeArgEncoderFacade(self, encodedLen, 8);
}

void *DeviceNewArgEncoderWithBufferBinding(void *self, void *, void *) {
    return MakeArgEncoderFacade(self, 256, 8);
}

void *FnNewArgEncoderWithBufferIndex(void *self, void *, uint64_t) {
    void *dev = CommonParent(self, nullptr);
    if (!dev) dev = R().defaultDevice;
    return MakeArgEncoderFacade(dev, 256, 8);
}

void *FnNewArgEncoderWithBufferIndexReflection(void *self, void *, uint64_t idx, void **outRefl) {
    if (outRefl) *outRefl = nullptr;
    return FnNewArgEncoderWithBufferIndex(self, nullptr, idx);
}

void *ArgEncDevice(void *self, void *) {
    std::lock_guard<std::mutex> l(gArgEncMutex);
    auto it = gArgEncoders.find(self);
    return it != gArgEncoders.end() ? it->second.device : R().defaultDevice;
}

void *ArgEncLabel(void *self, void *) {
    std::lock_guard<std::mutex> l(gArgEncMutex);
    auto it = gArgEncoders.find(self);
    return it != gArgEncoders.end() ? it->second.label : nullptr;
}

void ArgEncSetLabel(void *self, void *, void *label) {
    void *ret = label ? Msg<void *>(label, "retain") : nullptr;
    void *prev = nullptr;
    {
        std::lock_guard<std::mutex> l(gArgEncMutex);
        auto it = gArgEncoders.find(self);
        if (it != gArgEncoders.end()) {
            prev = it->second.label;
            it->second.label = ret;
            ret = nullptr;
        }
    }
    if (ret) MsgVoid(ret, "release");
    if (prev) MsgVoid(prev, "release");
}

uint64_t ArgEncEncodedLength(void *self, void *) {
    std::lock_guard<std::mutex> l(gArgEncMutex);
    auto it = gArgEncoders.find(self);
    return it != gArgEncoders.end() ? it->second.encodedLength : 256;
}

uint64_t ArgEncAlignment(void *self, void *) {
    std::lock_guard<std::mutex> l(gArgEncMutex);
    auto it = gArgEncoders.find(self);
    return it != gArgEncoders.end() ? it->second.alignment : 8;
}

void ArgEncSetArgumentBufferOffset(void *self, void *, void *buf, uint64_t offset) {
    void *ret = buf ? Msg<void *>(buf, "retain") : nullptr;
    void *prev = nullptr;
    {
        std::lock_guard<std::mutex> l(gArgEncMutex);
        auto it = gArgEncoders.find(self);
        if (it != gArgEncoders.end()) {
            prev = it->second.argBuffer;
            it->second.argBuffer = ret;
            it->second.argOffset = offset;
            ret = nullptr;
        }
    }
    if (ret) MsgVoid(ret, "release");
    if (prev) MsgVoid(prev, "release");
}

void ArgEncSetArgumentBufferArrayElement(void *self, void *, void *buf, uint64_t startOffset, uint64_t arrayElement) {
    const uint64_t stride = ArgEncEncodedLength(self, nullptr);
    ArgEncSetArgumentBufferOffset(self, nullptr, buf, startOffset + arrayElement * stride);
}

void ArgEncWriteSlotU64(void *self, uint64_t index, uint64_t val) {
    void *buf = nullptr;
    uint64_t baseOff = 0;
    {
        std::lock_guard<std::mutex> l(gArgEncMutex);
        auto it = gArgEncoders.find(self);
        if (it == gArgEncoders.end()) return;
        buf = it->second.argBuffer;
        baseOff = it->second.argOffset;
    }
    if (!buf) return;
    const uint64_t bufH = HandleOf(buf);
    if (!bufH) return;
    auto *ptr = reinterpret_cast<uint8_t *>(hm_metal_objc_buffer_contents(bufH));
    const uint64_t len = hm_metal_objc_buffer_length(bufH);
    const uint64_t pos = baseOff + index * 8ULL;
    if (ptr && pos + sizeof(uint64_t) <= len) {
        std::memcpy(ptr + pos, &val, sizeof(uint64_t));
    }
}

void ArgEncSetBuffer(void *self, void *, void *buf, uint64_t offset, uint64_t index) {
    const uint64_t h = HandleOf(buf);
    ArgEncWriteSlotU64(self, index, h ? (h + offset) : 0ULL);
}

void ArgEncSetBuffers(void *self, void *, void **bufs, const uint64_t *offsets, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i) {
        ArgEncSetBuffer(self, nullptr, bufs ? bufs[i] : nullptr, offsets ? offsets[i] : 0, r.location + i);
    }
}

void ArgEncSetTexture(void *self, void *, void *tex, uint64_t index) {
    ArgEncWriteSlotU64(self, index, HandleOf(tex));
}

void ArgEncSetTextures(void *self, void *, void **texs, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i) {
        ArgEncSetTexture(self, nullptr, texs ? texs[i] : nullptr, r.location + i);
    }
}

void ArgEncSetSampler(void *self, void *, void *samp, uint64_t index) {
    ArgEncWriteSlotU64(self, index, HandleOf(samp));
}

void ArgEncSetSamplers(void *self, void *, void **samps, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i) {
        ArgEncSetSampler(self, nullptr, samps ? samps[i] : nullptr, r.location + i);
    }
}

void ArgEncSetObjectAtIndex(void *self, void *, void *obj, uint64_t index) {
    ArgEncWriteSlotU64(self, index, HandleOf(obj));
}

void ArgEncSetObjectsRange(void *self, void *, void **objs, NSRange r) {
    for (uint64_t i = 0; i < r.length; ++i) {
        ArgEncWriteSlotU64(self, r.location + i, objs ? HandleOf(objs[i]) : 0ULL);
    }
}

void *ArgEncConstantDataAtIndex(void *self, void *, uint64_t index) {
    void *buf = nullptr;
    uint64_t baseOff = 0;
    {
        std::lock_guard<std::mutex> l(gArgEncMutex);
        auto it = gArgEncoders.find(self);
        if (it == gArgEncoders.end()) return nullptr;
        buf = it->second.argBuffer;
        baseOff = it->second.argOffset;
        if (!buf) {
            const size_t need = static_cast<size_t>((index + 1) * 16ULL);
            if (need > it->second.scratch.size() && need <= 65536) {
                it->second.scratch.resize(need, 0);
            }
            const size_t off = static_cast<size_t>(index * 16ULL);
            if (off < it->second.scratch.size()) return it->second.scratch.data() + off;
            return it->second.scratch.empty() ? nullptr : it->second.scratch.data();
        }
    }
    const uint64_t bufH = HandleOf(buf);
    if (bufH) {
        auto *ptr = reinterpret_cast<uint8_t *>(hm_metal_objc_buffer_contents(bufH));
        const uint64_t len = hm_metal_objc_buffer_length(bufH);
        const uint64_t pos = baseOff + index * 16ULL;
        if (ptr && pos < len) return ptr + pos;
        if (ptr && baseOff < len) return ptr + baseOff;
    }
    return nullptr;
}

void *ArgEncNewNestedEncoder(void *self, void *, uint64_t) {
    return MakeArgEncoderFacade(ArgEncDevice(self, nullptr), 128, 8);
}

void ArgEncDealloc(void *self, void *) {
    ArgEncoderState st;
    bool found = false;
    {
        std::lock_guard<std::mutex> l(gArgEncMutex);
        auto it = gArgEncoders.find(self);
        if (it != gArgEncoders.end()) {
            st = std::move(it->second);
            gArgEncoders.erase(it);
            found = true;
        }
    }
    if (found) {
        if (st.label) MsgVoid(st.label, "release");
        if (st.argBuffer) MsgVoid(st.argBuffer, "release");
        if (st.device) MsgVoid(st.device, "release");
    }
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}

void *DeviceNewIndirectCommandBuffer(void *self, void *, void *desc, uint64_t maxCount, uint64_t options) {
    void *cls = Cls("HMRealMetalIndirectCommandBuffer");
    if (!cls) return nullptr;
    void *obj = Msg<void *>(cls, "alloc");
    if (!obj) return nullptr;
    IndirectCommandBufferState st;
    st.device = self ? Msg<void *>(self, "retain") : nullptr;
    st.maxCommandCount = maxCount;
    st.options = options;
    st.commandTypes = desc ? Msg<uint64_t>(desc, "commandTypes") : 0;
    {
        std::lock_guard<std::mutex> l(gIcbMutex);
        gIcbStates[obj] = std::move(st);
    }
    return obj;
}

uint64_t DeviceMaxArgBufferSamplerCount(void *, void *) { return 16; }

void *IcbDevice(void *self, void *) {
    std::lock_guard<std::mutex> l(gIcbMutex);
    auto it = gIcbStates.find(self);
    return it != gIcbStates.end() ? it->second.device : R().defaultDevice;
}

void *IcbLabel(void *self, void *) {
    std::lock_guard<std::mutex> l(gIcbMutex);
    auto it = gIcbStates.find(self);
    return it != gIcbStates.end() ? it->second.label : nullptr;
}

void IcbSetLabel(void *self, void *, void *label) {
    void *ret = label ? Msg<void *>(label, "retain") : nullptr;
    void *prev = nullptr;
    {
        std::lock_guard<std::mutex> l(gIcbMutex);
        auto it = gIcbStates.find(self);
        if (it != gIcbStates.end()) {
            prev = it->second.label;
            it->second.label = ret;
            ret = nullptr;
        }
    }
    if (ret) MsgVoid(ret, "release");
    if (prev) MsgVoid(prev, "release");
}

uint64_t IcbSize(void *self, void *) {
    std::lock_guard<std::mutex> l(gIcbMutex);
    auto it = gIcbStates.find(self);
    return it != gIcbStates.end() ? it->second.maxCommandCount : 0;
}

uint64_t IcbAllocatedSize(void *self, void *) {
    return IcbSize(self, nullptr) * 64ULL;
}

MTLResourceID IcbGpuResourceID(void *self, void *) {
    return {reinterpret_cast<uint64_t>(self)};
}

void IcbResetWithRange(void *, void *, NSRange) {}

void *IcbRenderCommandAtIndex(void *self, void *, uint64_t idx) {
    void *cls = Cls("HMRealMetalIndirectRenderCommand");
    if (!cls) return nullptr;
    void *obj = Msg<void *>(cls, "alloc");
    if (!obj) return nullptr;
    {
        std::lock_guard<std::mutex> l(gIcbMutex);
        gIcbCmdRefs[obj] = {self, idx};
    }
    return Autorelease(obj);
}

void *IcbComputeCommandAtIndex(void *self, void *, uint64_t idx) {
    void *cls = Cls("HMRealMetalIndirectComputeCommand");
    if (!cls) return nullptr;
    void *obj = Msg<void *>(cls, "alloc");
    if (!obj) return nullptr;
    {
        std::lock_guard<std::mutex> l(gIcbMutex);
        gIcbCmdRefs[obj] = {self, idx};
    }
    return Autorelease(obj);
}

void IcbCmdDealloc(void *self, void *) {
    {
        std::lock_guard<std::mutex> l(gIcbMutex);
        gIcbCmdRefs.erase(self);
    }
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}

void IcbDealloc(void *self, void *) {
    IndirectCommandBufferState st;
    bool found = false;
    {
        std::lock_guard<std::mutex> l(gIcbMutex);
        auto it = gIcbStates.find(self);
        if (it != gIcbStates.end()) {
            st = std::move(it->second);
            gIcbStates.erase(it);
            found = true;
        }
    }
    if (found) {
        if (st.label) MsgVoid(st.label, "release");
        if (st.device) MsgVoid(st.device, "release");
    }
    if (R().runtime.object_dispose) R().runtime.object_dispose(self);
}

void NoOpObjRange(void *, void *, void *, NSRange) {}
void NoOpObjRangeObjU64(void *, void *, void *, NSRange, void *, uint64_t) {}
void NoOpIcbDraw(void *, void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t) {}
void NoOpIcbDrawIdx(void *, void *, uint64_t, uint64_t, uint64_t, void *, uint64_t, uint64_t, int64_t, uint64_t) {}
void NoOpIcbDispatch(void *, void *, MTLSize, MTLSize) {}
void NoOpIcbRegion(void *, void *, MTLRegion) {}

static std::atomic<uint64_t> gOrigCIContextWithMtlDevice {0};
static std::atomic<uint64_t> gOrigCIContextWithMtlDeviceOpts {0};

static void *MakeSoftwareCIContext(void *ciCls) {
    if (!ciCls) return nullptr;
    void *dictCls = Cls("NSDictionary");
    void *numCls = Cls("NSNumber");
    void *opts = nullptr;
    if (dictCls && numCls) {
        void *yesNum = Msg<void *>(numCls, "numberWithBool:", true);
        void *key = NsString("useSoftwareRenderer");
        if (yesNum && key) {
            opts = Msg<void *>(dictCls, "dictionaryWithObject:forKey:", yesNum, key);
        }
    }
    if (opts && Responds(ciCls, "contextWithOptions:")) {
        return Msg<void *>(ciCls, "contextWithOptions:", opts);
    }
    return Msg<void *>(ciCls, "context");
}

static void *HookCIContextWithMtlDevice(void *self, void *sel, void *dev) {
    if (AllowCoreImageGpuLibrary()) {
        if (const uint64_t orig = gOrigCIContextWithMtlDevice.load(std::memory_order_acquire)) {
            hm::probe::SyncCurrentGuestX18();
            void *ctx = reinterpret_cast<void *(*)(void *, void *, void *)>(orig)(self, sel, dev);
            if (ctx) return ctx;
        }
    }
    return MakeSoftwareCIContext(self);
}

static void *HookCIContextWithMtlDeviceOpts(void *self, void *sel, void *dev, void *opts) {
    if (AllowCoreImageGpuLibrary()) {
        if (const uint64_t orig = gOrigCIContextWithMtlDeviceOpts.load(std::memory_order_acquire)) {
            hm::probe::SyncCurrentGuestX18();
            void *ctx = reinterpret_cast<void *(*)(void *, void *, void *, void *)>(orig)(self, sel, dev, opts);
            if (ctx) return ctx;
        }
    }
    return MakeSoftwareCIContext(self);
}

void InstallCoreImageContextGuard() {
    // Keep fullSimulatorProcess (iconservicesagent / SpringBoard) on its exact native path.
    if (hm::probe::CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) ||
        IsIconServicesAgentProcess()) {
        return;
    }
    auto &r = R();
    void *ciCls = Cls("CIContext");
    if (!ciCls || !r.runtime.object_getClass || !r.runtime.class_getInstanceMethod || !r.runtime.method_setImplementation) {
        return;
    }
    void *meta = r.runtime.object_getClass(ciCls);
    if (!meta) return;
    if (!gOrigCIContextWithMtlDevice.load(std::memory_order_acquire)) {
        if (void *m = r.runtime.class_getInstanceMethod(meta, Sel("contextWithMTLDevice:"))) {
            void *orig = r.runtime.method_setImplementation(m, reinterpret_cast<void *>(&HookCIContextWithMtlDevice));
            gOrigCIContextWithMtlDevice.store(reinterpret_cast<uint64_t>(orig), std::memory_order_release);
        }
    }
    if (!gOrigCIContextWithMtlDeviceOpts.load(std::memory_order_acquire)) {
        if (void *m = r.runtime.class_getInstanceMethod(meta, Sel("contextWithMTLDevice:options:"))) {
            void *orig = r.runtime.method_setImplementation(m, reinterpret_cast<void *>(&HookCIContextWithMtlDeviceOpts));
            gOrigCIContextWithMtlDeviceOpts.store(reinterpret_cast<uint64_t>(orig), std::memory_order_release);
        }
    }
}

// ============================================================================
// MTLSharedEvent & CAMetalLayer / HMRealMetalDrawable
// ============================================================================
std::mutex gEventMutex;
std::unordered_map<void *, uint64_t> gEventValues;
uint64_t EvSignaledVal(void *s, void *) { std::lock_guard<std::mutex> l(gEventMutex); return gEventValues[s]; }
void EvSetSignaledVal(void *s, void *, uint64_t v) { std::lock_guard<std::mutex> l(gEventMutex); gEventValues[s] = v; }
bool EvWaitVal(void *, void *, uint64_t, uint64_t) { return true; }
void EvDealloc(void *s, void *) {
    { std::lock_guard<std::mutex> l(gEventMutex); gEventValues.erase(s); }
    if (R().runtime.object_dispose) R().runtime.object_dispose(s);
}

void *MetalLayerDevice(void *, void *) { return R().defaultDevice; }

void EnsureMetalLayerBridge() {
    if (R().metalLayerBridgeReady) return;
    // Leave QuartzCore's native -[CAMetalLayer nextDrawable] intact so CAMetalLayer
    // allocates real IOSurface-backed CAImageQueue drawables via
    // -[MTLDevice newTextureWithDescriptor:iosurface:plane:] and submits them to
    // backboardd/CARenderServer on -[CAMetalDrawable present].
    if (void *mlCls = Cls("CAMetalLayer")) {
        if (void *m = R().runtime.class_getInstanceMethod(mlCls, Sel("preferredDevice"))) {
            R().runtime.method_setImplementation(m, reinterpret_cast<void *>(&MetalLayerDevice));
        }
    }
    R().metalLayerBridgeReady = true;
}

// ============================================================================
// Runtime & Facade Registration
// ============================================================================
bool EnsureRuntime() {
    auto &r = R();
    std::lock_guard<std::mutex> lock(r.runtimeMutex);
    if (r.runtimeReady) return true;
    auto sym = [](const char *n) { return hm::probe::GuestObjcRuntimeSymbol(n); };
    r.runtime.objc_getClass = GuestFn<decltype(r.runtime.objc_getClass)>(sym("_objc_getClass"));
    r.runtime.objc_allocateClassPair = GuestFn<decltype(r.runtime.objc_allocateClassPair)>(sym("_objc_allocateClassPair"));
    r.runtime.objc_registerClassPair = GuestFn<decltype(r.runtime.objc_registerClassPair)>(sym("_objc_registerClassPair"));
    r.runtime.class_addMethod = GuestFn<decltype(r.runtime.class_addMethod)>(sym("_class_addMethod"));
    r.runtime.class_addProtocol = GuestFn<decltype(r.runtime.class_addProtocol)>(sym("_class_addProtocol"));
    r.runtime.class_getInstanceMethod = GuestFn<decltype(r.runtime.class_getInstanceMethod)>(sym("_class_getInstanceMethod"));
    r.runtime.sel_registerName = GuestFn<decltype(r.runtime.sel_registerName)>(sym("_sel_registerName"));
    r.runtime.sel_getName = GuestFn<decltype(r.runtime.sel_getName)>(sym("_sel_getName"));
    r.runtime.object_getClass = GuestFn<decltype(r.runtime.object_getClass)>(sym("_object_getClass"));
    r.runtime.class_getSuperclass = GuestFn<decltype(r.runtime.class_getSuperclass)>(sym("_class_getSuperclass"));
    r.runtime.class_getName = GuestFn<decltype(r.runtime.class_getName)>(sym("_class_getName"));
    r.runtime.class_getMethodImplementation = GuestFn<decltype(r.runtime.class_getMethodImplementation)>(sym("_class_getMethodImplementation"));
    r.runtime.method_getTypeEncoding = GuestFn<decltype(r.runtime.method_getTypeEncoding)>(sym("_method_getTypeEncoding"));
    r.runtime.method_setImplementation = GuestFn<decltype(r.runtime.method_setImplementation)>(sym("_method_setImplementation"));
    r.runtime.objc_getProtocol = GuestFn<decltype(r.runtime.objc_getProtocol)>(sym("_objc_getProtocol"));
    r.runtime.object_dispose = GuestFn<decltype(r.runtime.object_dispose)>(sym("_object_dispose"));
    r.runtime.dlopen = GuestFn<decltype(r.runtime.dlopen)>(sym("_dlopen"));
    r.runtime.dlsym = GuestFn<decltype(r.runtime.dlsym)>(sym("_dlsym"));
    if (!r.runtime.objc_getClass || !r.runtime.objc_allocateClassPair || !r.runtime.sel_registerName) return false;
    if (r.runtime.dlsym) {
        void *mtl = r.runtime.dlopen ? r.runtime.dlopen("/System/Library/Frameworks/Metal.framework/Metal", 1) : nullptr;
        void *h = mtl ? mtl : reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        r.entries.copyAllDevices = reinterpret_cast<decltype(r.entries.copyAllDevices)>(r.runtime.dlsym(h, "MTLCopyAllDevices"));
        r.entries.addDevice = reinterpret_cast<decltype(r.entries.addDevice)>(r.runtime.dlsym(h, "MTLAddDevice"));
        r.entries.createDefaultDevice = reinterpret_cast<decltype(r.entries.createDefaultDevice)>(r.runtime.dlsym(h, "MTLCreateSystemDefaultDevice"));
    }
    r.runtimeReady = true;
    return true;
}

bool EnsureFacades() {
    auto &r = R();
    std::lock_guard<std::mutex> lock(r.facadeMutex);
    if (r.facadesReady) return true;
    if (!EnsureRuntime()) return false;
    void *nsobj = Cls("NSObject");
    if (!nsobj) return false;

    if (void *cbBase = Cls("_MTLCommandBuffer")) {
        r.entries.notifyScheduled = reinterpret_cast<decltype(r.entries.notifyScheduled)>(
            r.runtime.class_getMethodImplementation(cbBase, Sel("didScheduleWithStartTime:endTime:error:")));
        r.entries.notifyCompleted = reinterpret_cast<decltype(r.entries.notifyCompleted)>(
            r.runtime.class_getMethodImplementation(cbBase, Sel("didCompleteWithStartTime:endTime:error:")));
        r.entries.addCompletedHandler = reinterpret_cast<decltype(r.entries.addCompletedHandler)>(
            r.runtime.class_getMethodImplementation(cbBase, Sel("addCompletedHandler:")));
    }

    const MethodEntry devM[] = {
        {"name", (void *)&DeviceName, "@16@0:8"},
        {"familyName", (void *)&DeviceFamilyName, "@16@0:8"},
        {"vendorName", (void *)&DeviceFamilyName, "@16@0:8"},
        {"productName", (void *)&DeviceName, "@16@0:8"},
        {"registryID", (void *)&DeviceRegistryID, "Q16@0:8"},
        {"maxBufferLength", (void *)&DeviceMaxBufferLen, "Q16@0:8"},
        {"maxColorAttachments", (void *)&DeviceMaxColorAtts, "Q16@0:8"},
        {"maxThreadgroupMemoryLength", (void *)&DeviceMaxThreadgroupMem, "Q16@0:8"},
        {"maxThreadsPerThreadgroup", (void *)&DeviceMaxThreadsPerTG, "{?=QQQ}16@0:8"},
        {"supportsFamily:", (void *)&DeviceSupportsFamily, "B24@0:8q16"},
        {"supportsFeatureSet:", (void *)&DeviceSupportsFeatureSet, "B24@0:8Q16"},
        {"supportsTextureSampleCount:", (void *)&DeviceSupportsTextureSampleCount, "B24@0:8Q16"},
        {"maxTextureWidth2D", (void *)&DeviceMaxTextureWidth2D, "Q16@0:8"},
        {"maxTextureHeight2D", (void *)&DeviceMaxTextureHeight2D, "Q16@0:8"},
        {"maxTextureDepth3D", (void *)&DeviceMaxTextureDepth3D, "Q16@0:8"},
        {"recommendedMaxWorkingSetSize", (void *)&DeviceRecommendedMaxWorkingSetSize, "Q16@0:8"},
        {"currentAllocatedSize", (void *)&DeviceCurrentAllocatedSize, "Q16@0:8"},
        {"sharedMemorySize", (void *)&DeviceSharedMemSize, "Q16@0:8"},
        {"dedicatedMemorySize", (void *)&DeviceDedicatedMemSize, "Q16@0:8"},
        {"newTextureLayoutWithDescriptor:isHeapOrBufferBacked:", (void *)&DeviceNewTextureLayout, "@28@0:8@16B24"},
        {"minimumLinearTextureAlignmentForPixelFormat:", (void *)&DeviceMinLinearTexAlign, "Q24@0:8Q16"},
        {"minimumTextureBufferAlignmentForPixelFormat:", (void *)&DeviceMinLinearTexAlign, "Q24@0:8Q16"},
        {"minBufferNoCopyAlignmentBytes", (void *)&DeviceMinBufferNoCopyAlign, "Q16@0:8"},
        {"featureProfile", (void *)&DeviceFeatureProfile, "Q16@0:8"},
        {"hasUnifiedMemory", (void *)&RetTrue, "B16@0:8"},
        {"isLowPower", (void *)&RetFalse, "B16@0:8"},
        {"isHeadless", (void *)&RetFalse, "B16@0:8"},
        {"isRemovable", (void *)&RetFalse, "B16@0:8"},
        {"newCommandQueue", (void *)&DeviceNewCommandQueue, "@16@0:8"},
        {"newCommandQueueWithMaxCommandBufferCount:", (void *)&DeviceNewCommandQueueMax, "@24@0:8Q16"},
        {"newCommandQueueWithDescriptor:", (void *)&DeviceNewCommandQueueDesc, "@24@0:8@16"},
        {"newTextureWithDescriptor:", (void *)&DeviceNewTexture, "@24@0:8@16"},
        {"newSharedTextureWithDescriptor:", (void *)&DeviceNewTexture, "@24@0:8@16"},
        {"newTextureWithDescriptor:iosurface:plane:", (void *)&DeviceNewTextureWithIOSurface, "@40@0:8@16^{__IOSurface=}24Q32"},
        {"newTextureWithDescriptor:iosurface:plane:slice:", (void *)&DeviceNewTextureWithIOSurfaceSlice, "@48@0:8@16^{__IOSurface=}24Q32Q40"},
        {"newTextureWithDescriptor:iosurface:plane:options:", (void *)&DeviceNewTextureWithIOSurfaceOptions, "@48@0:8@16^{__IOSurface=}24Q32Q40"},
        {"newTextureWithDescriptor:iosurface:plane:slice:options:", (void *)&DeviceNewTextureWithIOSurfaceSliceOptions, "@56@0:8@16^{__IOSurface=}24Q32Q40Q48"},
        {"gpuCoreCount", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxVertexAmplificationCount", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"deviceLinearTextureAlignmentBytes", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"linearTextureAlignmentBytes", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"iosurfaceTextureAlignmentBytes", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"iosurfaceReadOnlyTextureAlignmentBytes", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxVertexBuffers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxFragmentBuffers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxComputeBuffers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxTileBuffers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxVertexTextures", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxFragmentTextures", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxComputeTextures", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxTileTextures", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxVertexSamplers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxFragmentSamplers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxComputeSamplers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxTileSamplers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxComputeLocalMemorySizes", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxComputeThreadgroupMemory", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxComputeThreadgroupMemoryAlignmentBytes", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxPredicatedNestingDepth", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxRasterizationRateLayerCount", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxTextureLayers", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxTotalComputeThreadsPerThreadgroup", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"maxViewportCount", (void *)&DevicePrivateCount, "Q16@0:8"},
        {"minConstantBufferAlignmentBytes", (void *)&DeviceReturn256, "Q16@0:8"},
        {"minLinearTextureAlignmentForPixelFormat:", (void *)&DeviceMinLinearTexAlign, "Q24@0:8Q16"},
        {"linearTextureArrayAlignmentBytes", (void *)&DeviceReturn64, "Q16@0:8"},
        {"linearTextureArrayAlignmentSlice", (void *)&DeviceReturn64, "Q16@0:8"},
        {"deviceLinearReadOnlyTextureAlignmentBytes", (void *)&DeviceReturn64, "Q16@0:8"},
        {"maxTextureWidth1D", (void *)&DeviceReturn16384, "Q16@0:8"},
        {"maxTextureWidth3D", (void *)&DeviceReturn2048, "Q16@0:8"},
        {"maxTextureHeight3D", (void *)&DeviceReturn2048, "Q16@0:8"},
        {"maxTextureDimensionCube", (void *)&DeviceReturn16384, "Q16@0:8"},
        {"maxTextureBufferWidth", (void *)&DeviceReturn16384, "Q16@0:8"},
        {"maxVertexAttributes", (void *)&DeviceReturn31, "Q16@0:8"},
        {"maxInterpolants", (void *)&DeviceReturn32, "Q16@0:8"},
        {"maxInterpolatedComponents", (void *)&DeviceReturn124, "Q16@0:8"},
        {"maxFramebufferStorageBits", (void *)&DeviceReturn256, "Q16@0:8"},
        {"maxFunctionConstantIndices", (void *)&DeviceReturn65536, "Q16@0:8"},
        {"maxConstantBufferArguments", (void *)&DeviceReturn31, "Q16@0:8"},
        {"readWriteTextureSupport", (void *)&DeviceReturn2, "Q16@0:8"},
        {"argumentBuffersSupport", (void *)&RetOneU64, "Q16@0:8"},
        {"supportsSharedStorageTextures", (void *)&RetTrue, "B16@0:8"},
        {"supportsBufferWithIOSurface", (void *)&RetTrue, "B16@0:8"},
        {"supportsSharedTextureHandles", (void *)&RetTrue, "B16@0:8"},
        {"supportsRenderToLinearTextures", (void *)&RetTrue, "B16@0:8"},
        {"supportsLinearTextureFromSharedBuffer", (void *)&RetTrue, "B16@0:8"},
        {"supportsNonPrivateDepthStencilTextures", (void *)&RetTrue, "B16@0:8"},
        {"supportsSRGBwrites", (void *)&RetTrue, "B16@0:8"},
        {"supportsTextureSwizzle", (void *)&RetTrue, "B16@0:8"},
        {"supportsBGR10A2", (void *)&RetTrue, "B16@0:8"},
        {"supportsRGBA10A2Gamma", (void *)&RetTrue, "B16@0:8"},
        {"supports32BitFloatFiltering", (void *)&RetTrue, "B16@0:8"},
        {"supportsRenderTextureWrites", (void *)&RetTrue, "B16@0:8"},
        {"supportsRelaxedTextureViewRequirements", (void *)&RetTrue, "B16@0:8"},
        {"supportsSeparateDepthStencil", (void *)&RetTrue, "B16@0:8"},
        {"supportsRenderTargetTextureRotation", (void *)&RetTrue, "B16@0:8"},
        {"supportsFragmentOnlyEncoders", (void *)&RetTrue, "B16@0:8"},
        {"supportsLargeFramebufferConfigs", (void *)&RetTrue, "B16@0:8"},
        {"supportsASTCTextureCompression", (void *)&RetTrue, "B16@0:8"},
        {"supportsFastMathInfNaNPropagation", (void *)&RetTrue, "B16@0:8"},
        {"supportsInvariantVertexPosition", (void *)&RetTrue, "B16@0:8"},
        {"supportsComputeMemoryBarrier", (void *)&RetTrue, "B16@0:8"},
        {"supportsRenderMemoryBarrier", (void *)&RetTrue, "B16@0:8"},
        {"supportsPartialRenderMemoryBarrier", (void *)&RetTrue, "B16@0:8"},
        {"supportsDepthClipMode", (void *)&RetTrue, "B16@0:8"},
        {"supportsBaseVertexInstanceDrawing", (void *)&RetTrue, "B16@0:8"},
        {"supportsSamplerCompareFunction", (void *)&RetTrue, "B16@0:8"},
        {"supportsArrayOfTextures", (void *)&RetTrue, "B16@0:8"},
        {"supportsArrayOfSamplers", (void *)&RetTrue, "B16@0:8"},
        {"supportsFragmentBufferWrites", (void *)&RetTrue, "B16@0:8"},
        {"supportsRenderPassWithoutRenderTarget", (void *)&RetTrue, "B16@0:8"},
        {"supportsTextureOutOfBoundsReads", (void *)&RetTrue, "B16@0:8"},
        {"supportsQuadGroup", (void *)&RetTrue, "B16@0:8"},
        {"supportsQuadShufflesAndBroadcast", (void *)&RetTrue, "B16@0:8"},
        {"supportsNonUniformThreadgroupSize", (void *)&RetTrue, "B16@0:8"},
        {"supportsMipLevelsSmallerThanBlockSize", (void *)&RetTrue, "B16@0:8"},
        {"supportsConcurrentComputeDispatch", (void *)&RetTrue, "B16@0:8"},
        {"supportsReadWriteBufferArguments", (void *)&RetTrue, "B16@0:8"},
        {"supportsReadWriteTextureArguments", (void *)&RetTrue, "B16@0:8"},
        {"supportsExtendedYUVFormats", (void *)&RetTrue, "B16@0:8"},
        {"supportsLimitedYUVFormats", (void *)&RetTrue, "B16@0:8"},
        {"supportsPublicXR10Formats", (void *)&RetTrue, "B16@0:8"},
        {"supportsExtendedXR10Formats", (void *)&RetTrue, "B16@0:8"},
        {"supportsDynamicAttributeStride", (void *)&RetTrue, "B16@0:8"},
        {"supportsLinearTexture2DArray", (void *)&RetTrue, "B16@0:8"},
        {"supportsNativeHardwareFP16", (void *)&RetTrue, "B16@0:8"},
        {"supportsSIMDGroup", (void *)&RetTrue, "B16@0:8"},
        {"supportsSIMDShuffleAndFill", (void *)&RetTrue, "B16@0:8"},
        {"supportsSIMDReduction", (void *)&RetTrue, "B16@0:8"},
        {"supportsCorrectTextureUsageBits", (void *)&RetTrue, "B16@0:8"},
        {"supportsMemorylessRenderTargets", (void *)&DeviceSupportsMemorylessRenderTargets, "B16@0:8"},
        {"supportsTileShaders", (void *)&RetFalse, "B16@0:8"},
        {"supportsRasterOrderGroups", (void *)&RetFalse, "B16@0:8"},
        {"supportsYCBCRFormats12", (void *)&RetFalse, "B16@0:8"},
        {"supportsYCBCRPackedFormats12", (void *)&RetFalse, "B16@0:8"},
        {"supportsVertexAmplificationCount:", (void *)&RetFalse, "B24@0:8Q16"},
        {"newBufferWithLength:options:", (void *)&DeviceNewBufferLen, "@32@0:8Q16Q24"},
        {"newBufferWithBytes:length:options:", (void *)&DeviceNewBufferBytes, "@40@0:8r^v16Q24Q32"},
        {"newBufferWithBytesNoCopy:length:options:deallocator:", (void *)&DeviceNewBufferNoCopy, "@48@0:8^v16Q24Q32@?40"},
        {"newDefaultLibrary", (void *)&DeviceNewDefaultLibrary, "@16@0:8"},
        {"newDefaultLibraryWithBundle:error:", (void *)&DeviceNewDefaultLibraryBundle, "@32@0:8@16^@24"},
        {"newLibraryWithData:error:", (void *)&DeviceNewLibraryWithData, "@32@0:8@16^@24"},
        {"newLibraryWithURL:error:", (void *)&DeviceNewLibraryWithURL, "@32@0:8@16^@24"},
        {"newLibraryWithURL:options:error:", (void *)&DeviceNewLibraryWithURLOpts, "@40@0:8@16@24^@32"},
        {"newLibraryWithFile:error:", (void *)&DeviceNewLibraryWithFile, "@32@0:8@16^@24"},
        {"newLibraryWithFile:options:error:", (void *)&DeviceNewLibraryWithFileOpts, "@40@0:8@16@24^@32"},
        {"newLibraryWithSource:options:error:", (void *)&DeviceNewLibraryWithSource, "@40@0:8@16@24^@32"},
        {"newSamplerStateWithDescriptor:", (void *)&DeviceNewSampler, "@24@0:8@16"},
        {"newDepthStencilStateWithDescriptor:", (void *)&DeviceNewDepthStencil, "@24@0:8@16"},
        {"newRenderPipelineStateWithDescriptor:error:", (void *)&DeviceNewRenderPipeline, "@32@0:8@16^@24"},
        {"newRenderPipelineStateWithDescriptor:options:reflection:error:", (void *)&DeviceNewRenderPipelineOpts, "@48@0:8@16Q24^@32^@40"},
        {"newComputePipelineStateWithFunction:error:", (void *)&DeviceNewComputePipelineFn, "@32@0:8@16^@24"},
        {"newComputePipelineStateWithFunction:options:reflection:error:", (void *)&DeviceNewComputePipelineFnOpts, "@48@0:8@16Q24^@32^@40"},
        {"newComputePipelineStateWithDescriptor:error:", (void *)&DeviceNewComputePipelineDescErr, "@32@0:8@16^@24"},
        {"newComputePipelineStateWithDescriptor:options:reflection:error:", (void *)&DeviceNewComputePipelineDesc, "@48@0:8@16Q24^@32^@40"},
        {"newSharedEvent", (void *)&DeviceNewSharedEvent, "@16@0:8"},
        {"newEvent", (void *)&DeviceNewSharedEvent, "@16@0:8"},
        {"newArgumentEncoderWithArguments:", (void *)&DeviceNewArgEncoderWithArguments, "@24@0:8@16"},
        {"newArgumentEncoderWithBufferBinding:", (void *)&DeviceNewArgEncoderWithBufferBinding, "@24@0:8@16"},
        {"newIndirectCommandBufferWithDescriptor:maxCommandCount:options:", (void *)&DeviceNewIndirectCommandBuffer, "@40@0:8@16Q24Q32"},
        {"maxArgumentBufferSamplerCount", (void *)&DeviceMaxArgBufferSamplerCount, "Q16@0:8"},
        {"supportsDynamicLibraries", (void *)&RetFalse, "B16@0:8"},
        {"supportsRenderDynamicLibraries", (void *)&RetFalse, "B16@0:8"},
        {"supportsFunctionPointers", (void *)&RetFalse, "B16@0:8"},
        {"supportsFunctionPointersFromRender", (void *)&RetFalse, "B16@0:8"},
        {"supportsPrimitiveMotionBlur", (void *)&RetFalse, "B16@0:8"},
    };
    const MethodEntry texM[] = {
        {"device", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"setLabel:", (void *)&CommonSetLabel, "v24@0:8@16"},
        {"width", (void *)&TexWidth, "Q16@0:8"},
        {"height", (void *)&TexHeight, "Q16@0:8"},
        {"depth", (void *)&TexDepth, "Q16@0:8"},
        {"mipmapLevelCount", (void *)&TexMipCount, "Q16@0:8"},
        {"arrayLength", (void *)&TexArrayLen, "Q16@0:8"},
        {"sampleCount", (void *)&TexSamples, "Q16@0:8"},
        {"textureType", (void *)&TexType, "Q16@0:8"},
        {"pixelFormat", (void *)&TexFormat, "Q16@0:8"},
        {"usage", (void *)&TexUsage, "Q16@0:8"},
        {"storageMode", (void *)&TexStorage, "Q16@0:8"},
        {"cpuCacheMode", (void *)&TexCpuCacheMode, "Q16@0:8"},
        {"hazardTrackingMode", (void *)&TexHazardTrackingMode, "Q16@0:8"},
        {"resourceOptions", (void *)&TexResourceOptions, "Q16@0:8"},
        {"allowGPUOptimizedContents", (void *)&TexAllowGpuOptimized, "B16@0:8"},
        {"protectionOptions", (void *)&TexProtectionOptions, "Q16@0:8"},
        {"allocatedSize", (void *)&TexAllocatedSize, "Q16@0:8"},
        {"gpuResourceID", (void *)&TexGpuResourceID, "{?=Q}16@0:8"},
        {"isAliasable", (void *)&RetFalse, "B16@0:8"},
        {"setPurgeableState:", (void *)&TexPurgeable, "Q24@0:8Q16"},
        {"setResponsibleProcess:", (void *)&NoOpU64, "v20@0:8i16"},
        {"iosurface", (void *)&TexIOSurface, "^{__IOSurface=}16@0:8"},
        {"iosurfacePlane", (void *)&TexIOSurfacePlane, "Q16@0:8"},
        {"parentTexture", (void *)&TexParentTexture, "@16@0:8"},
        {"rootResource", (void *)&TexRootResource, "@16@0:8"},
        {"buffer", (void *)&TexBuffer, "@16@0:8"},
        {"bufferOffset", (void *)&TexBufferOffset, "Q16@0:8"},
        {"bufferBytesPerRow", (void *)&TexBufferBytesPerRow, "Q16@0:8"},
        {"parentRelativeLevel", (void *)&TexParentRelativeLevel, "Q16@0:8"},
        {"parentRelativeSlice", (void *)&TexParentRelativeSlice, "Q16@0:8"},
        {"isFramebufferOnly", (void *)&RetFalse, "B16@0:8"},
        {"isShareable", (void *)&RetTrue, "B16@0:8"},
        {"swizzle", (void *)&TexSwizzle, "{?=CCCC}16@0:8"},
        {"newTextureViewWithPixelFormat:", (void *)&TexNewViewFmt, "@24@0:8Q16"},
        {"newTextureViewWithPixelFormat:textureType:levels:slices:", (void *)&TexNewViewRange, "@64@0:8Q16Q24{_NSRange=QQ}32{_NSRange=QQ}48"},
        {"newTextureViewWithPixelFormat:textureType:levels:slices:swizzle:", (void *)&TexNewViewSwizzle, "@68@0:8Q16Q24{_NSRange=QQ}32{_NSRange=QQ}48{?=CCCC}64"},
        {"replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:", (void *)&TexReplaceRegionSlice, "v104@0:8{?={?=QQQ}{?=QQQ}}16Q64Q72r^v80Q88Q96"},
        {"replaceRegion:mipmapLevel:withBytes:bytesPerRow:", (void *)&TexReplaceRegion, "v88@0:8{?={?=QQQ}{?=QQQ}}16Q64r^v72Q80"},
        {"getBytes:bytesPerRow:bytesPerImage:fromRegion:mipmapLevel:slice:", (void *)&TexGetBytesSlice, "v104@0:8^v16Q24Q32{?={?=QQQ}{?=QQQ}}40Q88Q96"},
        {"getBytes:bytesPerRow:fromRegion:mipmapLevel:", (void *)&TexGetBytes, "v88@0:8^v16Q24{?={?=QQQ}{?=QQQ}}32Q80"},
        {"heap", (void *)&RetNil, "@16@0:8"},
    };
    const MethodEntry qM[] = {
        {"device", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"setLabel:", (void *)&CommonSetLabel, "v24@0:8@16"},
        {"commandBuffer", (void *)&QueueCommandBuffer, "@16@0:8"},
        {"commandBufferWithUnretainedReferences", (void *)&QueueCommandBuffer, "@16@0:8"},
        {"commandBufferWithDescriptor:", (void *)&QueueCommandBufferDesc, "@24@0:8@16"},
        {"setCompletionQueue:", (void *)&NoOpObj, "v24@0:8@16"},
        {"setSubmissionQueue:", (void *)&NoOpObj, "v24@0:8@16"},
        {"setGPUPriority:", (void *)&QueueSetGPUPriority, "B24@0:8Q16"},
        {"setGPUPriority:offset:", (void *)&QueueSetGPUPriorityOff, "B28@0:8Q16S24"},
        {"setBackgroundGPUPriority:", (void *)&QueueSetGPUPriority, "B24@0:8Q16"},
        {"setBackgroundGPUPriority:offset:", (void *)&QueueSetGPUPriorityOff, "B28@0:8Q16S24"},
    };
    const MethodEntry cbM[] = {
        {"commandQueue", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"setLabel:", (void *)&CommonSetLabel, "v24@0:8@16"},
        {"commit", (void *)&CBCommit, "v16@0:8"},
        {"commitAndWaitUntilSubmitted", (void *)&CBCommitAndWaitUntilSubmitted, "B16@0:8"},
        {"enqueue", (void *)&NoOpVoid, "v16@0:8"},
        {"waitUntilCompleted", (void *)&CBWait, "v16@0:8"},
        {"waitUntilComplete", (void *)&CBWait, "v16@0:8"},
        {"waitUntilScheduled", (void *)&CBWaitScheduled, "v16@0:8"},
        {"addCompletedHandler:", (void *)&CBAddCompletedHandler, "v24@0:8@?16"},
        {"status", (void *)&CBStatus, "Q16@0:8"},
        {"retainedReferences", (void *)&RetTrue, "B16@0:8"},
        {"setProtectionOptions:", (void *)&CBSetProtectionOptions, "v24@0:8Q16"},
        {"protectionOptions", (void *)&CBProtectionOptions, "Q16@0:8"},
        {"setResponsibleTaskIDs:count:", (void *)&NoOpObjU64, "v28@0:8r^I16I24"},
        {"renderCommandEncoderWithDescriptor:", (void *)&CBRenderEncoder, "@24@0:8@16"},
        {"blitCommandEncoder", (void *)&CBBlitEncoder, "@16@0:8"},
        {"blitCommandEncoderWithDescriptor:", (void *)&CBBlitEncoderDesc, "@24@0:8@16"},
        {"computeCommandEncoder", (void *)&CBComputeEncoder, "@16@0:8"},
        {"computeCommandEncoderWithDescriptor:", (void *)&CBComputeEncoderDesc, "@24@0:8@16"},
        {"computeCommandEncoderWithDispatchType:", (void *)&CBComputeEncoderDT, "@24@0:8Q16"},
        {"presentDrawable:", (void *)&CBPresentDrawable, "v24@0:8@16"},
        {"presentDrawable:atTime:", (void *)&CBPresentDrawableTime, "v32@0:8@16d24"},
        {"presentDrawable:afterMinimumDuration:", (void *)&CBPresentDrawableTime, "v32@0:8@16d24"},
        {"encodeSignalEvent:value:", (void *)&NoOpObjU64, "v32@0:8@16Q24"},
        {"encodeWaitForEvent:value:", (void *)&NoOpObjU64, "v32@0:8@16Q24"},
        {"pushDebugGroup:", (void *)&NoOpObj, "v24@0:8@16"},
        {"popDebugGroup", (void *)&NoOpVoid, "v16@0:8"},
    };
    const MethodEntry libM[] = {
        {"device", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"setLabel:", (void *)&CommonSetLabel, "v24@0:8@16"},
        {"type", (void *)&LibraryType, "q16@0:8"},
        {"installName", (void *)&RetNil, "@16@0:8"},
        {"overrideTriple", (void *)&RetNil, "@16@0:8"},
        {"functionNames", (void *)&LibraryFunctionNames, "@16@0:8"},
        {"externFunctionNames", (void *)&LibraryFunctionNames, "@16@0:8"},
        {"libraryData", (void *)&RetNil, "^v16@0:8"},
        {"newFunctionWithName:", (void *)&LibraryNewFunction, "@24@0:8@16"},
        {"newFunctionWithNameInternal:", (void *)&LibraryNewFunction, "@24@0:8@16"},
        {"newFunctionWithName:constantValues:error:", (void *)&LibraryNewFunctionConstants, "@40@0:8@16@24^@32"},
        {"newFunctionWithName:constantValues:pipelineLibrary:error:", (void *)&LibraryNewFunctionConstantsPL, "@48@0:8@16@24@32^@40"},
        {"newFunctionWithName:constantValues:functionCache:error:", (void *)&LibraryNewFunctionConstantsPL, "@48@0:8@16@24@32^@40"},
        {"newFunctionWithDescriptor:error:", (void *)&LibraryNewFunctionDescriptorNoArch, "@32@0:8@16^@24"},
        {"newFunctionWithDescriptor:destinationArchive:error:", (void *)&LibraryNewFunctionDescriptor, "@40@0:8@16@24^@32"},
        {"newSpecializedFunctionWithDescriptorInternal:destinationArchive:functionCache:error:", (void *)&LibraryNewSpecializedInternal, "@48@0:8@16@24@32^@40"},
    };
    const MethodEntry fnM[] = {
        {"name", (void *)&FunctionName, "@16@0:8"},
        {"functionType", (void *)&FunctionType, "Q16@0:8"},
        {"vertexAttributes", (void *)&FunctionVertexAttributes, "@16@0:8"},
        {"stageInputAttributes", (void *)&FunctionVertexAttributes, "@16@0:8"},
        {"newArgumentEncoderWithBufferIndex:", (void *)&FnNewArgEncoderWithBufferIndex, "@24@0:8Q16"},
        {"newArgumentEncoderWithBufferIndex:reflection:", (void *)&FnNewArgEncoderWithBufferIndexReflection, "@32@0:8Q16^@24"},
    };
    const MethodEntry pipeM[] = {
        {"device", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"supportIndirectCommandBuffers", (void *)&RetFalse, "B16@0:8"},
        {"maxTotalThreadsPerThreadgroup", (void *)&Ret256U64, "Q16@0:8"},
        {"threadgroupSizeMatchesTileSize", (void *)&RetFalse, "B16@0:8"},
        {"imageblockSampleLength", (void *)&RetZeroU64, "Q16@0:8"},
    };
    const MethodEntry bufM[] = {
        {"device", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"setLabel:", (void *)&CommonSetLabel, "v24@0:8@16"},
        {"length", (void *)&BufferLength, "Q16@0:8"},
        {"allocatedSize", (void *)&BufferLength, "Q16@0:8"},
        {"contents", (void *)&BufferContents, "^v16@0:8"},
        {"cpuCacheMode", (void *)&RetZeroU64, "Q16@0:8"},
        {"storageMode", (void *)&RetZeroU64, "Q16@0:8"},
        {"hazardTrackingMode", (void *)&RetZeroU64, "Q16@0:8"},
        {"resourceOptions", (void *)&RetZeroU64, "Q16@0:8"},
        {"isAliasable", (void *)&RetFalse, "B16@0:8"},
        {"setPurgeableState:", (void *)&TexPurgeable, "Q24@0:8Q16"},
        {"setResponsibleProcess:", (void *)&NoOpU64, "v20@0:8i16"},
        {"didModifyRange:", (void *)&BufferDidModifyRange, "v32@0:8{_NSRange=QQ}16"},
        {"heap", (void *)&RetNil, "@16@0:8"},
        {"newTextureWithDescriptor:offset:bytesPerRow:", (void *)&BufferNewTexture, "@40@0:8@16Q24Q32"},
        {"newLinearTextureWithDescriptor:offset:bytesPerRow:bytesPerImage:", (void *)&BufferNewLinearTexture, "@48@0:8@16Q24Q32Q40"},
    };
    const MethodEntry encM[] = {
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"setLabel:", (void *)&CommonSetLabel, "v24@0:8@16"},
        {"pushDebugGroup:", (void *)&NoOpObj, "v24@0:8@16"},
        {"popDebugGroup", (void *)&NoOpVoid, "v16@0:8"},
        {"insertDebugSignpost:", (void *)&NoOpObj, "v24@0:8@16"},
        {"setRenderPipelineState:", (void *)&EncSetPipeline, "v24@0:8@16"},
        {"setViewport:", (void *)&EncSetViewport, "v64@0:8{?=dddddd}16"},
        {"setViewports:count:", (void *)&EncSetViewports, "v32@0:8r^{?=dddddd}16Q24"},
        {"setScissorRect:", (void *)&EncSetScissor, "v48@0:8{?=QQQQ}16"},
        {"setScissorRects:count:", (void *)&EncSetScissorRects, "v32@0:8r^{?=QQQQ}16Q24"},
        {"setVertexBuffer:offset:atIndex:", (void *)&EncSetVertexBuffer, "v40@0:8@16Q24Q32"},
        {"setVertexBuffers:offsets:withRange:", (void *)&EncSetVertexBuffers, "v48@0:8r^@16r^Q24{_NSRange=QQ}32"},
        {"setVertexBufferOffset:atIndex:", (void *)&EncSetVertexBufOff, "v32@0:8Q16Q24"},
        {"setVertexBytes:length:atIndex:", (void *)&EncSetVertexBytes, "v40@0:8r^v16Q24Q32"},
        {"setVertexBuffer:offset:attributeStride:atIndex:", (void *)&EncSetVertexBufferStride, "v48@0:8@16Q24Q32Q40"},
        {"setVertexBuffers:offsets:attributeStrides:withRange:", (void *)&EncSetVertexBuffersStride, "v56@0:8r^@16r^Q24r^Q32{_NSRange=QQ}40"},
        {"setVertexBufferOffset:attributeStride:atIndex:", (void *)&EncSetVertexBufOffStride, "v40@0:8Q16Q24Q32"},
        {"setVertexBytes:length:attributeStride:atIndex:", (void *)&EncSetVertexBytesStride, "v48@0:8r^v16Q24Q32Q40"},
        {"setVertexTexture:atIndex:", (void *)&EncSetVertexTex, "v32@0:8@16Q24"},
        {"setVertexTextures:withRange:", (void *)&EncSetVertexTexs, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setVertexSamplerState:atIndex:", (void *)&EncSetVertexSamp, "v32@0:8@16Q24"},
        {"setVertexSamplerStates:withRange:", (void *)&EncSetVertexSamps, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setVertexSamplerState:lodMinClamp:lodMaxClamp:atIndex:", (void *)&EncSetVertexSampLod, "v40@0:8@16f24f28Q32"},
        {"setFragmentBuffer:offset:atIndex:", (void *)&EncSetFragmentBuffer, "v40@0:8@16Q24Q32"},
        {"setFragmentBuffers:offsets:withRange:", (void *)&EncSetFragmentBuffers, "v48@0:8r^@16r^Q24{_NSRange=QQ}32"},
        {"setFragmentBufferOffset:atIndex:", (void *)&EncSetFragmentBufOff, "v32@0:8Q16Q24"},
        {"setFragmentBytes:length:atIndex:", (void *)&EncSetFragmentBytes, "v40@0:8r^v16Q24Q32"},
        {"setFragmentTexture:atIndex:", (void *)&EncSetFragmentTex, "v32@0:8@16Q24"},
        {"setFragmentTextures:withRange:", (void *)&EncSetFragmentTexs, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setFragmentSamplerState:atIndex:", (void *)&EncSetFragmentSamp, "v32@0:8@16Q24"},
        {"setFragmentSamplerStates:withRange:", (void *)&EncSetFragmentSamps, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setFragmentSamplerState:lodMinClamp:lodMaxClamp:atIndex:", (void *)&EncSetFragmentSampLod, "v40@0:8@16f24f28Q32"},
        {"setDepthStencilState:", (void *)&EncSetDepthStencil, "v24@0:8@16"},
        {"setStencilReferenceValue:", (void *)&EncSetStencilRef, "v20@0:8I16"},
        {"setStencilFrontReferenceValue:backReferenceValue:", (void *)&EncSetStencilRefFB, "v24@0:8I16I20"},
        {"setCullMode:", (void *)&EncSetCullMode, "v24@0:8Q16"},
        {"setFrontFacingWinding:", (void *)&EncSetFrontFace, "v24@0:8Q16"},
        {"setTriangleFillMode:", (void *)&EncSetTriFill, "v24@0:8Q16"},
        {"setDepthClipMode:", (void *)&EncSetDepthClip, "v24@0:8Q16"},
        {"setBlendColorRed:green:blue:alpha:", (void *)&EncSetBlendColor, "v32@0:8f16f20f24f28"},
        {"setColorStoreAction:atIndex:", (void *)&EncSetColorStore, "v32@0:8Q16Q24"},
        {"setColorStoreActionOptions:atIndex:", (void *)&NoOpU64U64, "v32@0:8Q16Q24"},
        {"setDepthStoreAction:", (void *)&EncSetDepthStore, "v24@0:8Q16"},
        {"setDepthStoreActionOptions:", (void *)&NoOpU64, "v24@0:8Q16"},
        {"setStencilStoreAction:", (void *)&EncSetStencilStore, "v24@0:8Q16"},
        {"setStencilStoreActionOptions:", (void *)&NoOpU64, "v24@0:8Q16"},
        {"setDepthBias:slopeScale:clamp:", (void *)&NoOpF3, "v28@0:8f16f20f24"},
        {"setVisibilityResultMode:offset:", (void *)&NoOpU64U64, "v32@0:8Q16Q24"},
        {"memoryBarrierWithScope:afterStages:beforeStages:", (void *)&NoOpU64x3, "v40@0:8Q16Q24Q32"},
        {"memoryBarrierWithResources:count:afterStages:beforeStages:", (void *)&NoOpObjU64U64U64, "v48@0:8r^@16Q24Q32Q40"},
        {"useResource:usage:", (void *)&NoOpObjU64, "v32@0:8@16Q24"},
        {"useResources:count:usage:", (void *)&NoOpObjU64U64, "v40@0:8r^@16Q24Q32"},
        {"useResource:usage:stages:", (void *)&NoOpObjU64U64, "v40@0:8@16Q24Q32"},
        {"useResources:count:usage:stages:", (void *)&NoOpObjU64U64U64, "v48@0:8r^@16Q24Q32Q40"},
        {"useHeap:", (void *)&NoOpObj, "v24@0:8@16"},
        {"useHeaps:count:", (void *)&NoOpObjU64, "v32@0:8r^@16Q24"},
        {"useHeap:stages:", (void *)&NoOpObjU64, "v32@0:8@16Q24"},
        {"useHeaps:count:stages:", (void *)&NoOpObjU64U64, "v40@0:8r^@16Q24Q32"},
        {"executeCommandsInBuffer:withRange:", (void *)&NoOpObjRange, "v40@0:8@16{_NSRange=QQ}24"},
        {"executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:", (void *)&NoOpObjU64U64, "v40@0:8@16@24Q32"},
        {"drawPrimitives:vertexStart:vertexCount:", (void *)&EncDraw, "v40@0:8Q16Q24Q32"},
        {"drawPrimitives:vertexStart:vertexCount:instanceCount:", (void *)&EncDrawInst, "v48@0:8Q16Q24Q32Q40"},
        {"drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:", (void *)&EncDrawBaseInst, "v56@0:8Q16Q24Q32Q40Q48"},
        {"drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:", (void *)&EncDrawIdx, "v56@0:8Q16Q24Q32@40Q48"},
        {"drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:", (void *)&EncDrawIdxInst, "v64@0:8Q16Q24Q32@40Q48Q56"},
        {"drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:", (void *)&EncDrawIdxBase, "v80@0:8Q16Q24Q32@40Q48Q56q64Q72"},
        {"endEncoding", (void *)&EncEnd, "v16@0:8"},
    };
    const MethodEntry sampM[] = {
        {"device", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
    };
    const MethodEntry blitM[] = {
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"setLabel:", (void *)&CommonSetLabel, "v24@0:8@16"},
        {"pushDebugGroup:", (void *)&NoOpObj, "v24@0:8@16"},
        {"popDebugGroup", (void *)&NoOpVoid, "v16@0:8"},
        {"insertDebugSignpost:", (void *)&NoOpObj, "v24@0:8@16"},
        {"copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:", (void *)&BlitBufToBuf, "v56@0:8@16Q24@32Q40Q48"},
        {"copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:", (void *)&BlitBufToTex, "v120@0:8@16Q24Q32Q40{?=QQQ}48@72Q80Q88{?=QQQ}96"},
        {"copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:", (void *)&BlitBufToTexOpts, "v128@0:8@16Q24Q32Q40{?=QQQ}48@72Q80Q88{?=QQQ}96Q120"},
        {"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:", (void *)&BlitTexToBuf, "v120@0:8@16Q24Q32{?=QQQ}40{?=QQQ}64@88Q96Q104Q112"},
        {"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:", (void *)&BlitTexToBufOpts, "v128@0:8@16Q24Q32{?=QQQ}40{?=QQQ}64@88Q96Q104Q112Q120"},
        {"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:", (void *)&BlitTexToTex, "v136@0:8@16Q24Q32{?=QQQ}40{?=QQQ}64@88Q96Q104{?=QQQ}112"},
        {"copyFromTexture:toTexture:", (void *)&BlitTexWhole, "v32@0:8@16@24"},
        {"copyFromTexture:sourceSlice:sourceLevel:toTexture:destinationSlice:destinationLevel:sliceCount:levelCount:", (void *)&BlitTexSlices, "v80@0:8@16Q24Q32@40Q48Q56Q64Q72"},
        {"fillBuffer:range:value:", (void *)&BlitFillBuf, "v40@0:8@16{_NSRange=QQ}24C36"},
        {"generateMipmapsForTexture:", (void *)&BlitGenMips, "v24@0:8@16"},
        {"synchronizeResource:", (void *)&NoOpObj, "v24@0:8@16"},
        {"resetCommandsInBuffer:withRange:", (void *)&NoOpObjRange, "v40@0:8@16{_NSRange=QQ}24"},
        {"copyIndirectCommandBuffer:sourceRange:destination:destinationIndex:", (void *)&NoOpObjRangeObjU64, "v56@0:8@16{_NSRange=QQ}24@40Q48"},
        {"optimizeIndirectCommandBuffer:withRange:", (void *)&NoOpObjRange, "v40@0:8@16{_NSRange=QQ}24"},
        {"endEncoding", (void *)&BlitEnd, "v16@0:8"},
    };
    const MethodEntry dsM[] = {
        {"device", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"readsDepth", (void *)&DSReadsDepth, "B16@0:8"},
        {"readsStencil", (void *)&DSReadsStencil, "B16@0:8"},
        {"writesDepth", (void *)&DSWritesDepth, "B16@0:8"},
        {"writesStencil", (void *)&DSWritesStencil, "B16@0:8"},
    };
    const MethodEntry cpM[] = {
        {"device", (void *)&CommonParent, "@16@0:8"},
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"maxTotalThreadsPerThreadgroup", (void *)&CompMaxThreads, "Q16@0:8"},
        {"threadExecutionWidth", (void *)&CompExecWidth, "Q16@0:8"},
        {"staticThreadgroupMemoryLength", (void *)&CompStaticTGMem, "Q16@0:8"},
    };
    const MethodEntry ceM[] = {
        {"label", (void *)&CommonLabel, "@16@0:8"},
        {"setLabel:", (void *)&CommonSetLabel, "v24@0:8@16"},
        {"dispatchType", (void *)&RetZeroU64, "Q16@0:8"},
        {"pushDebugGroup:", (void *)&NoOpObj, "v24@0:8@16"},
        {"popDebugGroup", (void *)&NoOpVoid, "v16@0:8"},
        {"insertDebugSignpost:", (void *)&NoOpObj, "v24@0:8@16"},
        {"setComputePipelineState:", (void *)&CompSetPipeline, "v24@0:8@16"},
        {"setBuffer:offset:atIndex:", (void *)&CompSetBuffer, "v40@0:8@16Q24Q32"},
        {"setBuffers:offsets:withRange:", (void *)&CompSetBuffers, "v48@0:8r^@16r^Q24{_NSRange=QQ}32"},
        {"setBufferOffset:atIndex:", (void *)&CompSetBufOff, "v32@0:8Q16Q24"},
        {"setBytes:length:atIndex:", (void *)&CompSetBytes, "v40@0:8r^v16Q24Q32"},
        {"setTexture:atIndex:", (void *)&CompSetTex, "v32@0:8@16Q24"},
        {"setTextures:withRange:", (void *)&CompSetTexs, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setSamplerState:atIndex:", (void *)&CompSetSamp, "v32@0:8@16Q24"},
        {"setSamplerStates:withRange:", (void *)&CompSetSamps, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setThreadgroupMemoryLength:atIndex:", (void *)&CompSetTGMem, "v32@0:8Q16Q24"},
        {"dispatchThreadgroups:threadsPerThreadgroup:", (void *)&CompDispatchTG, "v64@0:8{?=QQQ}16{?=QQQ}40"},
        {"dispatchThreads:threadsPerThreadgroup:", (void *)&CompDispatchThreads, "v64@0:8{?=QQQ}16{?=QQQ}40"},
        {"dispatchThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerThreadgroup:", (void *)&CompDispatchIndirect, "v56@0:8@16Q24{?=QQQ}32"},
        {"memoryBarrierWithScope:", (void *)&CompMemBarrier, "v24@0:8Q16"},
        {"useResource:usage:", (void *)&NoOpObjU64, "v32@0:8@16Q24"},
        {"useResources:count:usage:", (void *)&NoOpObjU64U64, "v40@0:8r^@16Q24Q32"},
        {"useHeap:", (void *)&NoOpObj, "v24@0:8@16"},
        {"useHeaps:count:", (void *)&NoOpObjU64, "v32@0:8r^@16Q24"},
        {"executeCommandsInBuffer:withRange:", (void *)&NoOpObjRange, "v40@0:8@16{_NSRange=QQ}24"},
        {"executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:", (void *)&NoOpObjU64U64, "v40@0:8@16@24Q32"},
        {"endEncoding", (void *)&CompEnd, "v16@0:8"},
    };
    const MethodEntry fallbackM[] = {
        {"dealloc", (void *)&FacadeDealloc, "v16@0:8"},
        {"methodSignatureForSelector:", (void *)&FacadeMethodSig, "@24@0:8:16"},
        {"forwardInvocation:", (void *)&FacadeForwardInv, "v24@0:8@16"},
    };

    const MethodEntry *tables[kFacadeCount] = {devM, texM, qM, cbM, libM, fnM, pipeM, bufM, encM, sampM, blitM, dsM, cpM, ceM};
    const size_t counts[kFacadeCount] = {
        std::size(devM), std::size(texM), std::size(qM), std::size(cbM), std::size(libM),
        std::size(fnM), std::size(pipeM), std::size(bufM), std::size(encM), std::size(sampM),
        std::size(blitM), std::size(dsM), std::size(cpM), std::size(ceM)
    };
    const char *supers[kFacadeCount] = {
        "_MTLDevice", "_MTLResource", "_MTLCommandQueue", "_MTLCommandBuffer",
        "_MTLLibrary", "_MTLFunction", "_MTLRenderPipelineState", "_MTLBuffer",
        "_MTLRenderCommandEncoder", "_MTLSamplerState", "_MTLBlitCommandEncoder",
        "_MTLDepthStencilState", "_MTLComputePipelineState", "_MTLComputeCommandEncoder"
    };
    const char *protos[kFacadeCount][2] = {
        {"MTLDeviceSPI", "MTLDevice"}, {"MTLTexture", "MTLTextureImplementation"},
        {"MTLCommandQueueSPI", "MTLCommandQueue"}, {"MTLCommandBufferSPI", "MTLCommandBuffer"},
        {"MTLLibrary", nullptr}, {"MTLFunction", nullptr}, {"MTLRenderPipelineState", nullptr},
        {"MTLBuffer", nullptr}, {"MTLRenderCommandEncoder", nullptr}, {"MTLSamplerState", nullptr},
        {"MTLBlitCommandEncoder", nullptr}, {"MTLDepthStencilState", nullptr},
        {"MTLComputePipelineState", nullptr}, {"MTLComputeCommandEncoder", nullptr}
    };

    for (size_t i = 0; i < kFacadeCount; ++i) {
        void *cls = Cls(kFacadeNames[i]);
        if (!cls) {
            void *sup = Cls(supers[i]);
            if (!sup) sup = nsobj;
            cls = r.runtime.objc_allocateClassPair(sup, kFacadeNames[i], 0);
            if (!cls) return false;
            for (size_t j = 0; j < counts[i]; ++j)
                r.runtime.class_addMethod(cls, Sel(tables[i][j].sel), tables[i][j].imp, tables[i][j].types);
            for (const auto &fb : fallbackM)
                r.runtime.class_addMethod(cls, Sel(fb.sel), fb.imp, fb.types);
            for (int p = 0; p < 2 && protos[i][p]; ++p) {
                if (void *pr = r.runtime.objc_getProtocol(protos[i][p]))
                    r.runtime.class_addProtocol(cls, pr);
            }
            r.runtime.objc_registerClassPair(cls);
        }
        r.facadeClasses[i] = cls;
    }

    if (!Cls("HMRealMetalTextureLayout")) {
        if (void *tlCls = r.runtime.objc_allocateClassPair(nsobj, "HMRealMetalTextureLayout", 0)) {
            const MethodEntry tlM[] = {
                {"size", (void *)&TexLayoutSize, "Q16@0:8"},
                {"alignment", (void *)&TexLayoutAlignment, "Q16@0:8"},
                {"watermark", (void *)&TexLayoutWatermark, "{?=QQ}16@0:8"},
                {"initializeTextureMemory:", (void *)&TexLayoutInitialize, "v24@0:8^v16"},
                {"finalizeTextureMemory:", (void *)&TexLayoutFinalize, "v24@0:8^v16"},
                {"copyFromLinearBytes:linearOffset:linearBytesPerRow:linearBytesPerImage:toTextureMemory:textureSlice:textureLevel:textureRegion:", (void *)&TexLayoutCopyFromLinear, "v112@0:8r^v16Q24Q32Q40^v48Q56Q64{{?=QQQ}{?=QQQ}}72"},
                {"copyFromTextureMemory:textureSlice:textureLevel:textureRegion:toLinearBytes:linearOffset:linearBytesPerRow:linearBytesPerImage:", (void *)&TexLayoutCopyFromTexture, "v112@0:8r^v16Q24Q32{{?=QQQ}{?=QQQ}}40^v88Q96Q104Q112"},
                {"dealloc", (void *)&TexLayoutDealloc, "v16@0:8"},
            };
            for (const auto &m : tlM) r.runtime.class_addMethod(tlCls, Sel(m.sel), m.imp, m.types);
            r.runtime.objc_registerClassPair(tlCls);
        }
    }
    if (!Cls("HarmoniosMetalSharedEvent")) {
        if (void *evCls = r.runtime.objc_allocateClassPair(nsobj, "HarmoniosMetalSharedEvent", 0)) {
            const MethodEntry evM[] = {
                {"device", (void *)&MetalLayerDevice, "@16@0:8"},
                {"signaledValue", (void *)&EvSignaledVal, "Q16@0:8"},
                {"setSignaledValue:", (void *)&EvSetSignaledVal, "v24@0:8Q16"},
                {"waitUntilSignaledValue:timeoutMS:", (void *)&EvWaitVal, "B32@0:8Q16Q24"},
                {"dealloc", (void *)&EvDealloc, "v16@0:8"},
            };
            for (const auto &m : evM) r.runtime.class_addMethod(evCls, Sel(m.sel), m.imp, m.types);
            if (void *pr = r.runtime.objc_getProtocol("MTLSharedEvent")) r.runtime.class_addProtocol(evCls, pr);
            if (void *pr = r.runtime.objc_getProtocol("MTLEvent")) r.runtime.class_addProtocol(evCls, pr);
            r.runtime.objc_registerClassPair(evCls);
        }
    }
    auto regReflClass = [&](const char *name, const char *supName, const MethodEntry *ms, size_t n, const char *proto = nullptr) {
        if (Cls(name)) return;
        void *sup = supName ? Cls(supName) : nullptr;
        if (!sup) sup = nsobj;
        if (void *c = r.runtime.objc_allocateClassPair(sup, name, 0)) {
            for (size_t i = 0; i < n; ++i) r.runtime.class_addMethod(c, Sel(ms[i].sel), ms[i].imp, ms[i].types);
            if (proto) if (void *pr = r.runtime.objc_getProtocol(proto)) r.runtime.class_addProtocol(c, pr);
            r.runtime.objc_registerClassPair(c);
        }
    };
    const MethodEntry rpReflM[] = {
        {"vertexArguments", (void *)&ReflPipeVertexArgs, "@16@0:8"},
        {"vertexBindings", (void *)&ReflPipeVertexArgs, "@16@0:8"},
        {"fragmentArguments", (void *)&ReflPipeFragmentArgs, "@16@0:8"},
        {"fragmentBindings", (void *)&ReflPipeFragmentArgs, "@16@0:8"},
        {"tileArguments", (void *)&ReflPipeTileArgs, "@16@0:8"},
        {"tileBindings", (void *)&ReflPipeTileArgs, "@16@0:8"},
        {"dealloc", (void *)&ReflPipeDealloc, "v16@0:8"},
    };
    const MethodEntry argReflM[] = {
        {"name", (void *)&ReflArgName, "@16@0:8"},
        {"type", (void *)&ReflArgType, "Q16@0:8"},
        {"access", (void *)&ReflArgAccess, "Q16@0:8"},
        {"index", (void *)&ReflArgIndex, "Q16@0:8"},
        {"isActive", (void *)&ReflArgActive, "B16@0:8"},
        {"active", (void *)&ReflArgActive, "B16@0:8"},
        {"isUsed", (void *)&ReflArgActive, "B16@0:8"},
        {"used", (void *)&ReflArgActive, "B16@0:8"},
        {"isArgument", (void *)&ReflArgIsArg, "B16@0:8"},
        {"bufferAlignment", (void *)&ReflArgBufAlign, "Q16@0:8"},
        {"bufferDataSize", (void *)&ReflArgBufSize, "Q16@0:8"},
        {"bufferDataType", (void *)&ReflArgBufType, "Q16@0:8"},
        {"bufferStructType", (void *)&ReflArgBufStruct, "@16@0:8"},
        {"textureType", (void *)&ReflArgTexType, "Q16@0:8"},
        {"textureDataType", (void *)&ReflArgTexDataType, "Q16@0:8"},
        {"isDepthTexture", (void *)&ReflArgIsDepthTex, "B16@0:8"},
        {"arrayLength", (void *)&ReflArgArrayLen, "Q16@0:8"},
        {"threadgroupMemoryAlignment", (void *)&ReflArgTgAlign, "Q16@0:8"},
        {"threadgroupMemoryDataSize", (void *)&ReflArgTgSize, "Q16@0:8"},
        {"dealloc", (void *)&ReflArgDealloc, "v16@0:8"},
    };
    const MethodEntry stReflM[] = {
        {"members", (void *)&ReflStructMembers, "@16@0:8"},
        {"memberByName:", (void *)&ReflStructMemberByName, "@24@0:8@16"},
        {"dataType", (void *)&ReflStructDataType, "Q16@0:8"},
        {"dealloc", (void *)&ReflStructDealloc, "v16@0:8"},
    };
    const MethodEntry memReflM[] = {
        {"name", (void *)&ReflMemberName, "@16@0:8"},
        {"offset", (void *)&ReflMemberOffset, "Q16@0:8"},
        {"dataType", (void *)&ReflMemberDataType, "Q16@0:8"},
        {"argumentIndex", (void *)&ReflMemberArgIdx, "Q16@0:8"},
        {"structType", (void *)&ReflMemberStruct, "@16@0:8"},
        {"arrayType", (void *)&ReflMemberArray, "@16@0:8"},
        {"dealloc", (void *)&ReflMemberDealloc, "v16@0:8"},
    };
    const MethodEntry arrReflM[] = {
        {"elementType", (void *)&ReflArrayElemType, "Q16@0:8"},
        {"arrayLength", (void *)&ReflArrayLen, "Q16@0:8"},
        {"stride", (void *)&ReflArrayStride, "Q16@0:8"},
        {"elementStructType", (void *)&ReflArrayElemStruct, "@16@0:8"},
        {"elementArrayType", (void *)&ReflArrayElemArray, "@16@0:8"},
        {"dataType", (void *)&ReflArrayDataType, "Q16@0:8"},
        {"dealloc", (void *)&ReflArrayDealloc, "v16@0:8"},
    };
    const MethodEntry vaReflM[] = {
        {"name", (void *)&ReflVertexAttrName, "@16@0:8"},
        {"attributeIndex", (void *)&ReflVertexAttrIndex, "Q16@0:8"},
        {"attributeType", (void *)&ReflVertexAttrType, "Q16@0:8"},
        {"isActive", (void *)&ReflVertexAttrActive, "B16@0:8"},
        {"isPatchData", (void *)&ReflVertexAttrPatchData, "B16@0:8"},
        {"isPatchControlPointData", (void *)&ReflVertexAttrPatchCP, "B16@0:8"},
        {"dealloc", (void *)&ReflVertexAttrDealloc, "v16@0:8"},
    };
    regReflClass("HMRealMetalRenderPipelineReflection", "MTLRenderPipelineReflection", rpReflM, std::size(rpReflM));
    regReflClass("HMRealMetalArgument", "MTLArgument", argReflM, std::size(argReflM), "MTLBinding");
    regReflClass("HMRealMetalStructType", "MTLStructType", stReflM, std::size(stReflM));
    regReflClass("HMRealMetalStructMember", "MTLStructMember", memReflM, std::size(memReflM));
    regReflClass("HMRealMetalArrayType", "MTLArrayType", arrReflM, std::size(arrReflM));
    regReflClass("HMRealMetalVertexAttribute", "MTLVertexAttribute", vaReflM, std::size(vaReflM));

    const MethodEntry argEncM[] = {
        {"device", (void *)&ArgEncDevice, "@16@0:8"},
        {"label", (void *)&ArgEncLabel, "@16@0:8"},
        {"setLabel:", (void *)&ArgEncSetLabel, "v24@0:8@16"},
        {"encodedLength", (void *)&ArgEncEncodedLength, "Q16@0:8"},
        {"alignment", (void *)&ArgEncAlignment, "Q16@0:8"},
        {"setArgumentBuffer:offset:", (void *)&ArgEncSetArgumentBufferOffset, "v32@0:8@16Q24"},
        {"setArgumentBuffer:startOffset:arrayElement:", (void *)&ArgEncSetArgumentBufferArrayElement, "v40@0:8@16Q24Q32"},
        {"setBuffer:offset:atIndex:", (void *)&ArgEncSetBuffer, "v40@0:8@16Q24Q32"},
        {"setBuffers:offsets:withRange:", (void *)&ArgEncSetBuffers, "v48@0:8r^@16r^Q24{_NSRange=QQ}32"},
        {"setTexture:atIndex:", (void *)&ArgEncSetTexture, "v32@0:8@16Q24"},
        {"setTextures:withRange:", (void *)&ArgEncSetTextures, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setSamplerState:atIndex:", (void *)&ArgEncSetSampler, "v32@0:8@16Q24"},
        {"setSamplerStates:withRange:", (void *)&ArgEncSetSamplers, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"constantDataAtIndex:", (void *)&ArgEncConstantDataAtIndex, "^v24@0:8Q16"},
        {"setRenderPipelineState:atIndex:", (void *)&ArgEncSetObjectAtIndex, "v32@0:8@16Q24"},
        {"setRenderPipelineStates:withRange:", (void *)&ArgEncSetObjectsRange, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setComputePipelineState:atIndex:", (void *)&ArgEncSetObjectAtIndex, "v32@0:8@16Q24"},
        {"setComputePipelineStates:withRange:", (void *)&ArgEncSetObjectsRange, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setIndirectCommandBuffer:atIndex:", (void *)&ArgEncSetObjectAtIndex, "v32@0:8@16Q24"},
        {"setIndirectCommandBuffers:withRange:", (void *)&ArgEncSetObjectsRange, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setAccelerationStructure:atIndex:", (void *)&ArgEncSetObjectAtIndex, "v32@0:8@16Q24"},
        {"setVisibleFunctionTable:atIndex:", (void *)&ArgEncSetObjectAtIndex, "v32@0:8@16Q24"},
        {"setVisibleFunctionTables:withRange:", (void *)&ArgEncSetObjectsRange, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setIntersectionFunctionTable:atIndex:", (void *)&ArgEncSetObjectAtIndex, "v32@0:8@16Q24"},
        {"setIntersectionFunctionTables:withRange:", (void *)&ArgEncSetObjectsRange, "v40@0:8r^@16{_NSRange=QQ}24"},
        {"newArgumentEncoderForBufferAtIndex:", (void *)&ArgEncNewNestedEncoder, "@24@0:8Q16"},
        {"dealloc", (void *)&ArgEncDealloc, "v16@0:8"},
    };
    const MethodEntry icbM[] = {
        {"device", (void *)&IcbDevice, "@16@0:8"},
        {"label", (void *)&IcbLabel, "@16@0:8"},
        {"setLabel:", (void *)&IcbSetLabel, "v24@0:8@16"},
        {"size", (void *)&IcbSize, "Q16@0:8"},
        {"allocatedSize", (void *)&IcbAllocatedSize, "Q16@0:8"},
        {"gpuResourceID", (void *)&IcbGpuResourceID, "{?=Q}16@0:8"},
        {"cpuCacheMode", (void *)&RetZeroU64, "Q16@0:8"},
        {"storageMode", (void *)&RetZeroU64, "Q16@0:8"},
        {"hazardTrackingMode", (void *)&RetZeroU64, "Q16@0:8"},
        {"resourceOptions", (void *)&RetZeroU64, "Q16@0:8"},
        {"isAliasable", (void *)&RetFalse, "B16@0:8"},
        {"heap", (void *)&RetNil, "@16@0:8"},
        {"setPurgeableState:", (void *)&TexPurgeable, "Q24@0:8Q16"},
        {"resetWithRange:", (void *)&IcbResetWithRange, "v32@0:8{_NSRange=QQ}16"},
        {"indirectRenderCommandAtIndex:", (void *)&IcbRenderCommandAtIndex, "@24@0:8Q16"},
        {"indirectComputeCommandAtIndex:", (void *)&IcbComputeCommandAtIndex, "@24@0:8Q16"},
        {"dealloc", (void *)&IcbDealloc, "v16@0:8"},
    };
    const MethodEntry icbRenderM[] = {
        {"setRenderPipelineState:", (void *)&NoOpObj, "v24@0:8@16"},
        {"setVertexBuffer:offset:atIndex:", (void *)&NoOpObjU64U64, "v40@0:8@16Q24Q32"},
        {"setVertexBuffer:offset:attributeStride:atIndex:", (void *)&NoOpObjU64U64U64, "v48@0:8@16Q24Q32Q40"},
        {"setFragmentBuffer:offset:atIndex:", (void *)&NoOpObjU64U64, "v40@0:8@16Q24Q32"},
        {"drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:", (void *)&NoOpIcbDraw, "v56@0:8Q16Q24Q32Q40Q48"},
        {"drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:", (void *)&NoOpIcbDrawIdx, "v80@0:8Q16Q24Q32@40Q48Q56q64Q72"},
        {"reset", (void *)&NoOpVoid, "v16@0:8"},
        {"dealloc", (void *)&IcbCmdDealloc, "v16@0:8"},
    };
    const MethodEntry icbComputeM[] = {
        {"setComputePipelineState:", (void *)&NoOpObj, "v24@0:8@16"},
        {"setKernelBuffer:offset:atIndex:", (void *)&NoOpObjU64U64, "v40@0:8@16Q24Q32"},
        {"setKernelBuffer:offset:attributeStride:atIndex:", (void *)&NoOpObjU64U64U64, "v48@0:8@16Q24Q32Q40"},
        {"concurrentDispatchThreadgroups:threadsPerThreadgroup:", (void *)&NoOpIcbDispatch, "v64@0:8{?=QQQ}16{?=QQQ}40"},
        {"concurrentDispatchThreads:threadsPerThreadgroup:", (void *)&NoOpIcbDispatch, "v64@0:8{?=QQQ}16{?=QQQ}40"},
        {"setBarrier", (void *)&NoOpVoid, "v16@0:8"},
        {"clearBarrier", (void *)&NoOpVoid, "v16@0:8"},
        {"setThreadgroupMemoryLength:atIndex:", (void *)&NoOpU64U64, "v32@0:8Q16Q24"},
        {"setStageInRegion:", (void *)&NoOpIcbRegion, "v64@0:8{?={?=QQQ}{?=QQQ}}16"},
        {"reset", (void *)&NoOpVoid, "v16@0:8"},
        {"dealloc", (void *)&IcbCmdDealloc, "v16@0:8"},
    };
    regReflClass("HMRealMetalArgumentEncoder", nullptr, argEncM, std::size(argEncM), "MTLArgumentEncoder");
    regReflClass("HMRealMetalIndirectCommandBuffer", "_MTLResource", icbM, std::size(icbM), "MTLIndirectCommandBuffer");
    regReflClass("HMRealMetalIndirectRenderCommand", nullptr, icbRenderM, std::size(icbRenderM), "MTLIndirectRenderCommand");
    regReflClass("HMRealMetalIndirectComputeCommand", nullptr, icbComputeM, std::size(icbComputeM), "MTLIndirectComputeCommand");

    EnsureMetalLayerBridge();
    InstallFunctionConstantValuesHooks();
    InstallCoreImageContextGuard();
    r.facadesReady = true;
    static std::atomic<bool> s_tuneLogged {false};
    if (!s_tuneLogged.exchange(true, std::memory_order_relaxed)) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "[TUNE] metal_bridge_opt tls_sel=256 tls_cls=32 iosurf_dlsym_cached=1 rp_sels_cached=1");
    }
    return true;
}

bool EnsureQuartzCoreEntries() {
    auto &r = R();
    if (r.entries.currentMediaTime && r.entries.rendererQueueKey) return true;
    if (!EnsureRuntime()) return false;
    if (!r.runtime.dlsym) return false;
    hm::probe::SyncCurrentGuestX18();
    void *qc = r.runtime.dlopen
        ? r.runtime.dlopen("/System/Library/Frameworks/QuartzCore.framework/QuartzCore", 1)
        : nullptr;
    void *h = qc ? qc : reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    if (!r.entries.currentMediaTime) {
        r.entries.currentMediaTime = reinterpret_cast<double (*)()>(
            r.runtime.dlsym(h, "CACurrentMediaTime"));
    }
    if (!r.entries.rendererQueueKey) {
        if (void *sym = r.runtime.dlsym(h, "kCARendererMetalCommandQueue")) {
            r.entries.rendererQueueKey = *reinterpret_cast<void **>(sym);
        }
    }
    hm::probe::SyncCurrentGuestX18();
    if (!r.entries.rendererQueueKey) {
        r.entries.rendererQueueKey = NsString("kCARendererMetalCommandQueue");
    }
    return r.entries.currentMediaTime != nullptr && r.entries.rendererQueueKey != nullptr;
}

struct CGAffineTransform { double a, b, c, d, tx, ty; };

// Standalone CARenderer renders iOS UIWindowLayer trees with top-down layout
// (y=0 -> row 0) while keeping OpenGL/bottom-up texture V orientation for
// layer contents on contentsAreFlipped==YES layers (CGImage, CATintedImage,
// CABackingStore). Flipping contentsTransform post-flush (with implicit
// actions disabled) aligns all GPU-composited bitmaps/text upright with zero
struct StandaloneFlipRecord {
    CGAffineTransform origCt {1.0, 0.0, 0.0, 1.0, 0.0, 0.0};
    CGAffineTransform appliedCt {1.0, 0.0, 0.0, 1.0, 0.0, 0.0};
    double appliedFlipY = 0.0;
    bool swappedGravity = false;
    std::string origGravity;
    std::string appliedGravity;
    bool mirroredCenter = false;
    CGRect origCenter {{0.0, 0.0}, {1.0, 1.0}};
    CGRect appliedCenter {{0.0, 0.0}, {1.0, 1.0}};
    uint64_t lastSeenFrame = 0;
};

struct StandaloneFlipSession {
    std::unordered_map<void *, StandaloneFlipRecord> records;
    uint64_t frameCounter = 0;
};

static std::mutex g_standaloneFlipMu;
static std::unordered_map<RendererSessionState *, std::shared_ptr<StandaloneFlipSession>> g_standaloneFlipSessions;

static bool AffineClose(const CGAffineTransform &a, const CGAffineTransform &b) {
    return std::fabs(a.a - b.a) < 1e-3 && std::fabs(a.b - b.b) < 1e-3 &&
           std::fabs(a.c - b.c) < 1e-3 && std::fabs(a.d - b.d) < 1e-3 &&
           std::fabs(a.tx - b.tx) < 1e-2 && std::fabs(a.ty - b.ty) < 1e-2;
}

static bool RectClose(const CGRect &a, const CGRect &b) {
    return std::fabs(a.origin.x - b.origin.x) < 1e-3 &&
           std::fabs(a.origin.y - b.origin.y) < 1e-3 &&
           std::fabs(a.size.width - b.size.width) < 1e-3 &&
           std::fabs(a.size.height - b.size.height) < 1e-3;
}

static CGAffineTransform ComposeFlipY(const CGAffineTransform &ct, double flipY) {
    return CGAffineTransform {
        ct.a, ct.b, -ct.c, -ct.d,
        ct.tx + ct.c * flipY,
        ct.ty + ct.d * flipY
    };
}

static const char *SwapVerticalContentsGravityCStr(const char *grav) {
    if (!grav) return nullptr;
    if (std::strcmp(grav, "top") == 0) return "bottom";
    if (std::strcmp(grav, "bottom") == 0) return "top";
    if (std::strcmp(grav, "topLeft") == 0) return "bottomLeft";
    if (std::strcmp(grav, "bottomLeft") == 0) return "topLeft";
    if (std::strcmp(grav, "topRight") == 0) return "bottomRight";
    if (std::strcmp(grav, "bottomRight") == 0) return "topRight";
    return nullptr;
}

// Fast batched standalone layer normalization:
// 1. Aligns contentsAreFlipped==YES bitmaps/text upright with zero CPU re-rasterization
//    and without disturbing layout or hit-testing.
// 2. Upgrades vector/procedural layers (CAShapeLayer, CATextLayer, CAGradientLayer) and
//    shouldRasterize layers stuck at 1x scale to native Retina displayScale.
size_t NormalizeStandaloneLayerContentsOrientation(void *rootLayer, double displayScale, uint32_t frameDiagIdx) {
    if (!rootLayer) return 0;
    auto &r = R();
    if (!r.runtime.dlsym) return 0;

    struct FlipSyms {
        RendererSessionState *session = nullptr;
        MsgSendFn msgSend = nullptr;
        unsigned long (*cfGetTypeID)(const void *) = nullptr;
        void *(*cfCopyTypeIDDesc)(unsigned long) = nullptr;
        void (*cfRelease)(const void *) = nullptr;
        unsigned long (*cgImageGetTypeID)() = nullptr;
        unsigned long (*ioSurfGetTypeID)() = nullptr;
        unsigned long (*caImgQueueGetTypeID)() = nullptr;
        const char *(*objGetClassName)(void *) = nullptr;
        unsigned long cgImgTid = 0;
        unsigned long ioSurfTid = 0;
        unsigned long caImgQueueTid = 0;
        void *metalLayerCls = nullptr;
        void *eaglLayerCls = nullptr;
        void *backdropLayerCls = nullptr;
        void *portalLayerCls = nullptr;
        void *layerHostCls = nullptr;
        void *sdfLayerCls = nullptr;
        void *sdfElemLayerCls = nullptr;
        void *transformLayerCls = nullptr;
        void *shapeLayerCls = nullptr;
        void *textLayerCls = nullptr;
        void *gradientLayerCls = nullptr;
        void *txCls = nullptr;
        void *selBegin = nullptr;
        void *selCommit = nullptr;
        void *selSetDisableActions = nullptr;
        void *selIsHidden = nullptr;
        void *selNeedsDisplay = nullptr;
        void *selContents = nullptr;
        void *selContentsAreFlipped = nullptr;
        void *selBounds = nullptr;
        void *selContentsTransform = nullptr;
        void *selSetContentsTransform = nullptr;
        void *selContentsGravity = nullptr;
        void *selSetContentsGravity = nullptr;
        void *selContentsCenter = nullptr;
        void *selSetContentsCenter = nullptr;
        void *selContentsScale = nullptr;
        void *selSetContentsScale = nullptr;
        void *selShouldRasterize = nullptr;
        void *selRasterizationScale = nullptr;
        void *selSetRasterizationScale = nullptr;
        void *selMask = nullptr;
        void *selSublayers = nullptr;
        void *selCount = nullptr;
        void *selObjectAtIndex = nullptr;
        void *selUTF8String = nullptr;
        void *kResizeGravity = nullptr;
        std::unordered_map<void *, uint8_t> classFlags;
    };
    static thread_local FlipSyms s {};
    if (s.session != &r) {
        s = {};
        s.session = &r;
        s.msgSend = GetMsgSend();
        void *rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        hm::probe::SyncCurrentGuestX18();
        s.cfGetTypeID = reinterpret_cast<unsigned long (*)(const void *)>(r.runtime.dlsym(rtldDefault, "CFGetTypeID"));
        s.cfCopyTypeIDDesc = reinterpret_cast<void *(*)(unsigned long)>(r.runtime.dlsym(rtldDefault, "CFCopyTypeIDDescription"));
        s.cfRelease = reinterpret_cast<void (*)(const void *)>(r.runtime.dlsym(rtldDefault, "CFRelease"));
        s.cgImageGetTypeID = reinterpret_cast<unsigned long (*)()>(r.runtime.dlsym(rtldDefault, "CGImageGetTypeID"));
        s.ioSurfGetTypeID = reinterpret_cast<unsigned long (*)()>(r.runtime.dlsym(rtldDefault, "IOSurfaceGetTypeID"));
        s.caImgQueueGetTypeID = reinterpret_cast<unsigned long (*)()>(r.runtime.dlsym(rtldDefault, "CAImageQueueGetTypeID"));
        s.objGetClassName = reinterpret_cast<const char *(*)(void *)>(r.runtime.dlsym(rtldDefault, "object_getClassName"));
        if (s.cgImageGetTypeID) s.cgImgTid = s.cgImageGetTypeID();
        if (s.ioSurfGetTypeID) s.ioSurfTid = s.ioSurfGetTypeID();
        if (s.caImgQueueGetTypeID) s.caImgQueueTid = s.caImgQueueGetTypeID();
        hm::probe::SyncCurrentGuestX18();
        s.metalLayerCls = Cls("CAMetalLayer");
        s.eaglLayerCls = Cls("CAEAGLLayer");
        s.backdropLayerCls = Cls("CABackdropLayer");
        s.portalLayerCls = Cls("CAPortalLayer");
        s.layerHostCls = Cls("CALayerHost");
        s.sdfLayerCls = Cls("CASDFLayer");
        s.sdfElemLayerCls = Cls("CASDFElementLayer");
        s.transformLayerCls = Cls("CATransformLayer");
        s.shapeLayerCls = Cls("CAShapeLayer");
        s.textLayerCls = Cls("CATextLayer");
        s.gradientLayerCls = Cls("CAGradientLayer");
        s.txCls = Cls("CATransaction");
        s.selBegin = Sel("begin");
        s.selCommit = Sel("commit");
        s.selSetDisableActions = Sel("setDisableActions:");
        s.selIsHidden = Sel("isHidden");
        s.selNeedsDisplay = Sel("needsDisplay");
        s.selContents = Sel("contents");
        s.selContentsAreFlipped = Sel("contentsAreFlipped");
        s.selBounds = Sel("bounds");
        s.selContentsTransform = Sel("contentsTransform");
        s.selSetContentsTransform = Sel("setContentsTransform:");
        s.selContentsGravity = Sel("contentsGravity");
        s.selSetContentsGravity = Sel("setContentsGravity:");
        s.selContentsCenter = Sel("contentsCenter");
        s.selSetContentsCenter = Sel("setContentsCenter:");
        s.selContentsScale = Sel("contentsScale");
        s.selSetContentsScale = Sel("setContentsScale:");
        s.selShouldRasterize = Sel("shouldRasterize");
        s.selRasterizationScale = Sel("rasterizationScale");
        s.selSetRasterizationScale = Sel("setRasterizationScale:");
        s.selMask = Sel("mask");
        s.selSublayers = Sel("sublayers");
        s.selCount = Sel("count");
        s.selObjectAtIndex = Sel("objectAtIndex:");
        s.selUTF8String = Sel("UTF8String");
        s.classFlags.reserve(64);
    }
    const MsgSendFn msgSend = s.msgSend;
    if (!msgSend) return 0;

    constexpr uint8_t kClassSkipContents = 1u << 0;
    constexpr uint8_t kClassVectorLayer = 1u << 1;
    auto classifyLayerClass = [&](void *cls) -> uint8_t {
        if (!cls) return 0;
        auto it = s.classFlags.find(cls);
        if (__builtin_expect(it != s.classFlags.end(), 1)) return it->second;
        uint8_t flags = 0;
        void *curCls = cls;
        for (int hop = 0; hop < 8 && curCls; ++hop) {
            if ((s.metalLayerCls && curCls == s.metalLayerCls) ||
                (s.eaglLayerCls && curCls == s.eaglLayerCls) ||
                (s.backdropLayerCls && curCls == s.backdropLayerCls) ||
                (s.portalLayerCls && curCls == s.portalLayerCls) ||
                (s.layerHostCls && curCls == s.layerHostCls) ||
                (s.sdfLayerCls && curCls == s.sdfLayerCls) ||
                (s.sdfElemLayerCls && curCls == s.sdfElemLayerCls) ||
                (s.transformLayerCls && curCls == s.transformLayerCls)) {
                flags |= kClassSkipContents;
                break;
            }
            if ((s.shapeLayerCls && curCls == s.shapeLayerCls) ||
                (s.textLayerCls && curCls == s.textLayerCls) ||
                (s.gradientLayerCls && curCls == s.gradientLayerCls)) {
                flags |= kClassVectorLayer;
            }
            if (!r.runtime.class_getSuperclass) break;
            curCls = r.runtime.class_getSuperclass(curCls);
        }
        s.classFlags.emplace(cls, flags);
        return flags;
    };

    static std::atomic<uint32_t> s_flipLogs {0};
    const bool collectDiag = s_flipLogs.load(std::memory_order_relaxed) < 12;
    const bool enforceRetina = std::isfinite(displayScale) && displayScale > 1.05 && displayScale <= 6.0;

    std::shared_ptr<StandaloneFlipSession> flipSessPtr;
    {
        std::lock_guard<std::mutex> flipLock(g_standaloneFlipMu);
        auto &slot = g_standaloneFlipSessions[&r];
        if (!slot) slot = std::make_shared<StandaloneFlipSession>();
        flipSessPtr = slot;
    }
    auto &flipSess = *flipSessPtr;
    const uint64_t curFrame = ++flipSess.frameCounter;

    bool txOpened = false;
    auto ensureTx = [&]() {
        if (!txOpened && s.txCls) {
            MsgFastVoid(msgSend, s.txCls, s.selBegin);
            MsgFastVoid(msgSend, s.txCls, s.selSetDisableActions, true);
            txOpened = true;
        }
    };

    size_t flippedCount = 0;
    size_t scaleUpgradedCount = 0;
    size_t alreadyFlippedCount = 0;
    size_t cgImgCount = 0;
    size_t tintedCount = 0;
    size_t backingCount = 0;
    size_t otherCount = 0;
    size_t needsDisplayCount = 0;
    double sampleAfterD = 0.0;
    double sampleAfterTy = 0.0;
    double sampleBackingAfterD = 0.0;
    double sampleBackingAfterTy = 0.0;
    bool hasBackingSample = false;

    static thread_local std::vector<std::pair<void *, int>> stack;
    static thread_local std::unordered_set<void *> visited;
    stack.clear();
    visited.clear();
    if (stack.capacity() < 256) stack.reserve(256);
    if (visited.bucket_count() < 512) visited.reserve(512);

    hm::probe::SyncCurrentGuestX18();
    stack.emplace_back(rootLayer, 0);
    while (!stack.empty()) {
        auto [cur, depth] = stack.back();
        stack.pop_back();
        if (!cur || depth > 128 || visited.size() >= 16384) continue;
        if (!visited.insert(cur).second) continue;

        if (depth > 0 && MsgFast<uint8_t>(msgSend, cur, s.selIsHidden) != 0) {
            continue;
        }

        void *cls = r.runtime.object_getClass ? r.runtime.object_getClass(cur) : nullptr;
        const uint8_t clsFlags = classifyLayerClass(cls);
        const bool skipContents = (clsFlags & kClassSkipContents) != 0;

        // Upgrade procedural vector layers (CAShapeLayer, CATextLayer, CAGradientLayer) and
        // shouldRasterize layers stuck at 1x scale so text/vector paths/gradients render crisp.
        if (enforceRetina) {
            if ((clsFlags & kClassVectorLayer) != 0) {
                const double cs = MsgFast<double>(msgSend, cur, s.selContentsScale);
                if (cs > 0.0 && cs < displayScale - 0.1) {
                    ensureTx();
                    MsgFastVoid(msgSend, cur, s.selSetContentsScale, displayScale);
                    ++scaleUpgradedCount;
                }
            }
            if (MsgFast<uint8_t>(msgSend, cur, s.selShouldRasterize) != 0) {
                const double rs = MsgFast<double>(msgSend, cur, s.selRasterizationScale);
                if (rs > 0.0 && rs < displayScale - 0.1) {
                    ensureTx();
                    MsgFastVoid(msgSend, cur, s.selSetRasterizationScale, displayScale);
                    ++scaleUpgradedCount;
                }
            }
        }

        bool qualifiesForFlip = false;
        void *contents = nullptr;
        unsigned long tid = 0;
        CGRect b {};

        if (!skipContents) {
            if (collectDiag && MsgFast<uint8_t>(msgSend, cur, s.selNeedsDisplay) != 0) {
                ++needsDisplayCount;
            }
            contents = MsgFast<void *>(msgSend, cur, s.selContents);
            if (contents) {
                if (s.cfGetTypeID) {
                    tid = s.cfGetTypeID(contents);
                }
                const bool isIOSurf = (s.ioSurfTid != 0 && tid == s.ioSurfTid);
                const bool isImgQueue = (s.caImgQueueTid != 0 && tid == s.caImgQueueTid);
                if (!isIOSurf && !isImgQueue && MsgFast<uint8_t>(msgSend, cur, s.selContentsAreFlipped) != 0) {
                    b = MsgFast<CGRect>(msgSend, cur, s.selBounds);
                    if (b.size.height > 0.0) {
                        qualifiesForFlip = true;
                    }
                }
            }
        }

        auto recIt = flipSess.records.find(cur);
        if (qualifiesForFlip) {
            const CGAffineTransform ct = MsgFast<CGAffineTransform>(msgSend, cur, s.selContentsTransform);
            const double flipY = 2.0 * b.origin.y + b.size.height;
            bool flippedNow = false;
            StandaloneFlipRecord *rec = nullptr;

            if (recIt != flipSess.records.end()) {
                rec = &recIt->second;
                rec->lastSeenFrame = curFrame;
                if (AffineClose(ct, rec->appliedCt)) {
                    if (std::fabs(rec->appliedFlipY - flipY) > 0.01) {
                        const CGAffineTransform desired = ComposeFlipY(rec->origCt, flipY);
                        ensureTx();
                        MsgFastVoid(msgSend, cur, s.selSetContentsTransform, desired);
                        rec->appliedCt = desired;
                        rec->appliedFlipY = flipY;
                        flippedNow = true;
                    } else {
                        ++alreadyFlippedCount;
                    }
                } else if (ct.d > 0.0) {
                    const CGAffineTransform desired = ComposeFlipY(ct, flipY);
                    ensureTx();
                    MsgFastVoid(msgSend, cur, s.selSetContentsTransform, desired);
                    rec->origCt = ct;
                    rec->appliedCt = desired;
                    rec->appliedFlipY = flipY;
                    flippedNow = true;
                } else if (ct.d < 0.0) {
                    ++alreadyFlippedCount;
                }
            } else if (ct.d > 0.0) {
                const CGAffineTransform desired = ComposeFlipY(ct, flipY);
                ensureTx();
                MsgFastVoid(msgSend, cur, s.selSetContentsTransform, desired);
                auto [it, _] = flipSess.records.emplace(cur, StandaloneFlipRecord {});
                rec = &it->second;
                rec->origCt = ct;
                rec->appliedCt = desired;
                rec->appliedFlipY = flipY;
                rec->lastSeenFrame = curFrame;
                flippedNow = true;
            } else if (ct.d < 0.0) {
                ++alreadyFlippedCount;
            }

            if (rec) {
                if (void *gravObj = MsgFast<void *>(msgSend, cur, s.selContentsGravity)) {
                    if (gravObj != s.kResizeGravity) {
                        const char *gravStr = MsgFast<const char *>(msgSend, gravObj, s.selUTF8String);
                        if (gravStr) {
                            if (!s.kResizeGravity && std::strcmp(gravStr, "resize") == 0) {
                                s.kResizeGravity = gravObj;
                                rec->swappedGravity = false;
                            } else if (!rec->swappedGravity || std::strcmp(gravStr, rec->appliedGravity.c_str()) != 0) {
                                if (const char *swapped = SwapVerticalContentsGravityCStr(gravStr)) {
                                    ensureTx();
                                    MsgFastVoid(msgSend, cur, s.selSetContentsGravity, NsString(swapped));
                                    rec->swappedGravity = true;
                                    rec->origGravity = gravStr;
                                    rec->appliedGravity = swapped;
                                } else {
                                    rec->swappedGravity = false;
                                }
                            }
                        }
                    } else {
                        rec->swappedGravity = false;
                    }
                }
                const CGRect cc = MsgFast<CGRect>(msgSend, cur, s.selContentsCenter);
                if (cc.size.height > 1e-4 && cc.size.height < 1.0 - 1e-4) {
                    const double mirroredY = 1.0 - (cc.origin.y + cc.size.height);
                    if (std::fabs(mirroredY - cc.origin.y) > 1e-3 &&
                            (!rec->mirroredCenter || !RectClose(cc, rec->appliedCenter))) {
                        const double clampedY = std::max(0.0, std::min(1.0 - cc.size.height, mirroredY));
                        const CGRect desiredCc {{cc.origin.x, clampedY}, cc.size};
                        ensureTx();
                        MsgFastVoid(msgSend, cur, s.selSetContentsCenter, desiredCc);
                        rec->mirroredCenter = true;
                        rec->origCenter = cc;
                        rec->appliedCenter = desiredCc;
                    }
                }
            }

            if (flippedNow) {
                if (collectDiag) {
                    const bool isCGImg = (s.cgImgTid != 0 && tid == s.cgImgTid);
                    const char *clsName = s.objGetClassName ? s.objGetClassName(contents) : nullptr;
                    const bool isTinted = (clsName && std::strcmp(clsName, "CATintedImage") == 0);
                    bool isBacking = false;
                    if (!isCGImg && !isTinted) {
                        if (clsName && (std::strcmp(clsName, "CABackingStore") == 0 ||
                            std::strstr(clsName, "Backing") != nullptr)) {
                            isBacking = true;
                        } else if (tid && s.cfCopyTypeIDDesc) {
                            void *desc = s.cfCopyTypeIDDesc(tid);
                            if (desc) {
                                const char *cfDesc = MsgFast<const char *>(msgSend, desc, s.selUTF8String);
                                if (cfDesc && (std::strstr(cfDesc, "CABackingStore") != nullptr ||
                                    std::strstr(cfDesc, "Backing") != nullptr)) {
                                    isBacking = true;
                                }
                                if (s.cfRelease) s.cfRelease(desc);
                            }
                        }
                    }
                    if (isCGImg) ++cgImgCount;
                    else if (isTinted) ++tintedCount;
                    else if (isBacking) ++backingCount;
                    else ++otherCount;

                    if (flippedCount == 0) {
                        const CGAffineTransform after = MsgFast<CGAffineTransform>(msgSend, cur, s.selContentsTransform);
                        sampleAfterD = after.d;
                        sampleAfterTy = after.ty;
                    }
                    if (isBacking && !hasBackingSample) {
                        const CGAffineTransform after = MsgFast<CGAffineTransform>(msgSend, cur, s.selContentsTransform);
                        sampleBackingAfterD = after.d;
                        sampleBackingAfterTy = after.ty;
                        hasBackingSample = true;
                    }
                }
                ++flippedCount;
            }
        } else if (recIt != flipSess.records.end()) {
            const StandaloneFlipRecord &rec = recIt->second;
            const CGAffineTransform ct = MsgFast<CGAffineTransform>(msgSend, cur, s.selContentsTransform);
            if (AffineClose(ct, rec.appliedCt)) {
                ensureTx();
                MsgFastVoid(msgSend, cur, s.selSetContentsTransform, rec.origCt);
            }
            if (rec.swappedGravity) {
                if (void *gravObj = MsgFast<void *>(msgSend, cur, s.selContentsGravity)) {
                    const char *gravStr = MsgFast<const char *>(msgSend, gravObj, s.selUTF8String);
                    if (gravStr && std::strcmp(gravStr, rec.appliedGravity.c_str()) == 0) {
                        ensureTx();
                        MsgFastVoid(msgSend, cur, s.selSetContentsGravity, NsString(rec.origGravity.c_str()));
                    }
                }
            }
            if (rec.mirroredCenter) {
                const CGRect cc = MsgFast<CGRect>(msgSend, cur, s.selContentsCenter);
                if (RectClose(cc, rec.appliedCenter)) {
                    ensureTx();
                    MsgFastVoid(msgSend, cur, s.selSetContentsCenter, rec.origCenter);
                }
            }
            flipSess.records.erase(recIt);
        }

        if (void *mask = MsgFast<void *>(msgSend, cur, s.selMask)) {
            if (mask != cur) stack.emplace_back(mask, depth + 1);
        }
        if (void *subs = MsgFast<void *>(msgSend, cur, s.selSublayers)) {
            const uint64_t cnt = MsgFast<uint64_t>(msgSend, subs, s.selCount);
            for (uint64_t i = 0; i < cnt && i < 4096; ++i) {
                if (void *child = MsgFast<void *>(msgSend, subs, s.selObjectAtIndex, i)) {
                    stack.emplace_back(child, depth + 1);
                }
            }
        }
    }

    if ((curFrame & 0xFFu) == 0 && flipSess.records.size() > 256) {
        for (auto it = flipSess.records.begin(); it != flipSess.records.end(); ) {
            if (curFrame - it->second.lastSeenFrame > 600) {
                it = flipSess.records.erase(it);
            } else {
                ++it;
            }
        }
    }

    if (txOpened && s.txCls) {
        MsgFastVoid(msgSend, s.txCls, s.selCommit);
    }
    hm::probe::SyncCurrentGuestX18();

    if ((flippedCount > 0 || scaleUpgradedCount > 0 || frameDiagIdx == 0 || frameDiagIdx == 10) &&
            s_flipLogs.fetch_add(1, std::memory_order_relaxed) < 12) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "[TUNE] ca_flip_contents_ct frame=%{public}u flipped=%{public}zu scaleUp=%{public}zu already=%{public}zu (cgImg=%{public}zu tinted=%{public}zu backing=%{public}zu other=%{public}zu needsDisp=%{public}zu) after=(d=%{public}.2f ty=%{public}.2f) backingAfter=(d=%{public}.2f ty=%{public}.2f)",
            frameDiagIdx, flippedCount, scaleUpgradedCount, alreadyFlippedCount, cgImgCount, tintedCount, backingCount,
            otherCount, needsDisplayCount, sampleAfterD, sampleAfterTy,
            sampleBackingAfterD, sampleBackingAfterTy);
    }
    return flippedCount + scaleUpgradedCount;
}

// Reverts in-place contentsTransform / contentsGravity / contentsCenter flips
// applied by NormalizeStandaloneLayerContentsOrientation so software
// renderInContext: + hm_rgba_to_bgra_bottom_up does not double-flip layers
// upside-down after a CARenderer fault or fallback.
size_t RestoreStandaloneLayerContentsOrientation(void *rootLayer) {
    auto &r = R();
    std::shared_ptr<StandaloneFlipSession> flipSessPtr;
    {
        std::lock_guard<std::mutex> flipLock(g_standaloneFlipMu);
        auto sessIt = g_standaloneFlipSessions.find(&r);
        if (sessIt == g_standaloneFlipSessions.end() || !sessIt->second) {
            return 0;
        }
        flipSessPtr = sessIt->second;
    }
    auto &flipSess = *flipSessPtr;
    if (flipSess.records.empty()) {
        return 0;
    }
    if (!rootLayer) {
        flipSess.records.clear();
        return 0;
    }
    const MsgSendFn msgSend = GetMsgSend();
    if (!msgSend) {
        flipSess.records.clear();
        return 0;
    }

    void *txCls = Cls("CATransaction");
    void *selBegin = Sel("begin");
    void *selCommit = Sel("commit");
    void *selFlush = Sel("flush");
    void *selSetDisableActions = Sel("setDisableActions:");
    void *selContentsTransform = Sel("contentsTransform");
    void *selSetContentsTransform = Sel("setContentsTransform:");
    void *selContentsGravity = Sel("contentsGravity");
    void *selSetContentsGravity = Sel("setContentsGravity:");
    void *selContentsCenter = Sel("contentsCenter");
    void *selSetContentsCenter = Sel("setContentsCenter:");
    void *selMask = Sel("mask");
    void *selSublayers = Sel("sublayers");
    void *selCount = Sel("count");
    void *selObjectAtIndex = Sel("objectAtIndex:");
    void *selUTF8String = Sel("UTF8String");

    bool txOpened = false;
    auto ensureTx = [&]() {
        if (!txOpened && txCls) {
            MsgFastVoid(msgSend, txCls, selBegin);
            MsgFastVoid(msgSend, txCls, selSetDisableActions, true);
            txOpened = true;
        }
    };

    size_t restoredCount = 0;
    static thread_local std::vector<std::pair<void *, int>> restoreStack;
    static thread_local std::unordered_set<void *> restoreVisited;
    restoreStack.clear();
    restoreVisited.clear();
    if (restoreStack.capacity() < 256) restoreStack.reserve(256);
    if (restoreVisited.bucket_count() < 512) restoreVisited.reserve(512);

    hm::probe::SyncCurrentGuestX18();
    restoreStack.emplace_back(rootLayer, 0);
    while (!restoreStack.empty() && !flipSess.records.empty()) {
        auto [cur, depth] = restoreStack.back();
        restoreStack.pop_back();
        if (!cur || depth > 128 || restoreVisited.size() >= 16384) continue;
        if (!restoreVisited.insert(cur).second) continue;

        if (auto recIt = flipSess.records.find(cur); recIt != flipSess.records.end()) {
            const StandaloneFlipRecord &rec = recIt->second;
            bool layerRestored = false;
            const CGAffineTransform ct = MsgFast<CGAffineTransform>(msgSend, cur, selContentsTransform);
            if (AffineClose(ct, rec.appliedCt) || (ct.d < 0.0 && rec.origCt.d > 0.0)) {
                ensureTx();
                MsgFastVoid(msgSend, cur, selSetContentsTransform, rec.origCt);
                layerRestored = true;
            }
            if (rec.swappedGravity) {
                if (void *gravObj = MsgFast<void *>(msgSend, cur, selContentsGravity)) {
                    const char *gravStr = MsgFast<const char *>(msgSend, gravObj, selUTF8String);
                    if (gravStr && std::strcmp(gravStr, rec.appliedGravity.c_str()) == 0) {
                        ensureTx();
                        MsgFastVoid(msgSend, cur, selSetContentsGravity, NsString(rec.origGravity.c_str()));
                        layerRestored = true;
                    }
                }
            }
            if (rec.mirroredCenter) {
                const CGRect cc = MsgFast<CGRect>(msgSend, cur, selContentsCenter);
                if (RectClose(cc, rec.appliedCenter)) {
                    ensureTx();
                    MsgFastVoid(msgSend, cur, selSetContentsCenter, rec.origCenter);
                    layerRestored = true;
                }
            }
            if (layerRestored) ++restoredCount;
            flipSess.records.erase(recIt);
        }

        if (void *mask = MsgFast<void *>(msgSend, cur, selMask)) {
            if (mask != cur) restoreStack.emplace_back(mask, depth + 1);
        }
        if (void *subs = MsgFast<void *>(msgSend, cur, selSublayers)) {
            const uint64_t cnt = MsgFast<uint64_t>(msgSend, subs, selCount);
            for (uint64_t i = 0; i < cnt && i < 4096; ++i) {
                if (void *child = MsgFast<void *>(msgSend, subs, selObjectAtIndex, i)) {
                    restoreStack.emplace_back(child, depth + 1);
                }
            }
        }
    }

    flipSess.records.clear();
    if (txOpened && txCls) {
        MsgFastVoid(msgSend, txCls, selCommit);
        MsgFastVoid(msgSend, txCls, selFlush);
    }
    hm::probe::SyncCurrentGuestX18();

    if (restoredCount > 0) {
        static std::atomic<uint32_t> s_restoreLogs {0};
        if (s_restoreLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
                "Restored standalone layer contents orientation for renderInContext: fallback restored=%{public}zu",
                restoredCount);
        }
    }
    return restoredCount;
}

thread_local HmVkSwapchainPresentFn t_swapchainPresentFn = nullptr;
thread_local const uint32_t *t_layerRegions = nullptr;
thread_local size_t t_layerRegionCount = 0;

} // namespace

// ============================================================================
// Public C ABI Exports
// ============================================================================
extern "C" {

bool hm_ca_renderer_register_default_metal_device() {
    if (!EnsureFacades()) return false;
    auto &r = R();
    if (!r.defaultDevice) {
        const uint64_t devH = hm_metal_objc_device_create();
        if (!devH) return false;
        r.defaultDevice = MakeFacade(FacadeKind::Device, devH);
        if (!r.defaultDevice) return false;
    }
    if (r.defaultDevice && r.entries.addDevice && !r.defaultDeviceAdded) {
        r.defaultDeviceAdded = true;
        hm::probe::SyncCurrentGuestX18();
        if (r.entries.copyAllDevices) {
            (void)r.entries.copyAllDevices();
            hm::probe::SyncCurrentGuestX18();
        }
        r.entries.addDevice(r.defaultDevice);
        hm::probe::SyncCurrentGuestX18();
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "Registered clean Rust-backed Vulkan MTLDevice pid=%{public}u", CurrentPid());
    }
    return r.defaultDevice != nullptr;
}

bool hm_ca_renderer_flush_metal_layers() {
    return DrainReadyCommandBuffers();
}

void hm_ca_renderer_cleanup_session() {
    hm_gpu_pid_cleanup(CurrentPid());
    g_anyGlassRegistered.store(hm_gpu_glass_has_any(), std::memory_order_release);
    ClearTlsActiveEncoder();
    auto &r = R();
    if (r.layerTarget.pendingFence) {
        hm_metal_objc_command_buffer_release(r.layerTarget.pendingFence);
        r.layerTarget.pendingFence = 0;
        r.layerTarget.fencesReleased.fetch_add(1, std::memory_order_relaxed);
    }
    r.layerTarget.renderer = nullptr;
    r.layerTarget.texture = nullptr;
    r.layerTarget.textureAlt = nullptr;
    r.layerTarget.queue = nullptr;
    r.layerTarget.root = nullptr;
    r.layerTarget.context = nullptr;
    r.layerTarget.width = 0;
    r.layerTarget.height = 0;
    r.layerTarget.logicalWidth = 0;
    r.layerTarget.logicalHeight = 0;
    r.layerTarget.busy.store(false, std::memory_order_release);
    r.layerTarget.poisoned.store(false, std::memory_order_release);
    r.layerTarget.consecutiveAborts.store(0, std::memory_order_release);
    std::lock_guard<std::mutex> lock(r.handleMutex);
    for (auto &kv : r.handles) ReleaseRustHandle(kv.second.kind, kv.second.handle);
    r.handles.clear();
    InvalidateHandleCache();
    {
        std::lock_guard<std::mutex> flipLock(g_standaloneFlipMu);
        g_standaloneFlipSessions.erase(&r);
    }
}

bool hm_ca_renderer_supports_native_liquid_glass() {
    static std::atomic<int> cached {-1};
    const int v = cached.load(std::memory_order_acquire);
    if (v >= 0) return v != 0;
    uint64_t devHandle = 0;
    auto &r = R();
    if (r.defaultDevice) {
        devHandle = HandleOf(r.defaultDevice);
    }
    bool releaseShared = false;
    if (!devHandle) {
        devHandle = hm_metal_objc_get_shared_device();
        releaseShared = (devHandle != 0);
    }
    if (!devHandle) return false;
    const bool supported = hm_metal_objc_device_supports_framebuffer_fetch(devHandle);
    if (releaseShared) {
        hm_metal_objc_device_release(devHandle);
    }
    cached.store(supported ? 1 : 0, std::memory_order_release);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
        "Native Apple Liquid Glass (FramebufferFetch) supported=%{public}d", int(supported));
    return supported;
}

uint8_t hm_ca_glass_alloc_or_update(uint8_t existingId, const HmGlassDescriptor *desc) {
    const uint8_t id = hm_gpu_glass_alloc_or_update(CurrentPid(), existingId, desc);
    if (id != 0) g_anyGlassRegistered.store(true, std::memory_order_release);
    return id;
}
bool hm_ca_glass_has_any() {
    const bool has = hm_gpu_glass_has_any();
    g_anyGlassRegistered.store(has, std::memory_order_release);
    return has;
}
void hm_ca_glass_set_occluder_top_y(float topY) { hm_gpu_glass_set_occluder_top_y(CurrentPid(), topY); }
bool hm_ca_glass_take_dirty() { return hm_gpu_glass_take_dirty(); }
void hm_ca_glass_get_target_size(uint32_t *outW, uint32_t *outH) { hm_gpu_glass_get_target_size(outW, outH); }

// Legacy probe stubs (kept for linker ABI compatibility with scene_guard)
int hm_ca_renderer_probe(char *json, size_t len) {
    if (json && len) std::snprintf(json, len, "{\"status\":\"removed-legacy-probe\"}");
    return -1;
}
int hm_ca_renderer_probe_scene1(char *j, size_t l) { return hm_ca_renderer_probe(j, l); }
int hm_ca_renderer_probe_scene2(char *j, size_t l) { return hm_ca_renderer_probe(j, l); }
int hm_ca_renderer_probe_scene3(char *j, size_t l) { return hm_ca_renderer_probe(j, l); }

int hm_ca_renderer_render_layer(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight, uint8_t *output, size_t outputSize,
    char *err, size_t errLen) {
    auto fail = [&](const std::string &message) {
        if (err && errLen) {
            const size_t count = std::min(message.size(), errLen - 1);
            std::memcpy(err, message.data(), count);
            err[count] = '\0';
        }
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
            "real layer render failed: %{public}s", message.c_str());
        return 1;
    };

    if (!rootLayer || !width || !height ||
            !std::isfinite(logicalWidth) || !std::isfinite(logicalHeight) ||
            logicalWidth <= 0.0 || logicalHeight <= 0.0 ||
            !std::isfinite(width / logicalWidth) || !std::isfinite(height / logicalHeight) ||
            (output && outputSize < static_cast<size_t>(width) * height * 4)) {
        return fail("invalid layer render arguments");
    }

    if (!hm_ca_renderer_register_default_metal_device() || !EnsureQuartzCoreEntries()) {
        return fail("could not initialize real CARenderer Metal/QuartzCore facade");
    }
    (void)hm_ca_renderer_flush_metal_layers();

    auto &r = R();
    auto &target = r.layerTarget;
    if (target.poisoned.load(std::memory_order_acquire)) {
        return fail("layer target is poisoned by an earlier incomplete render");
    }
    bool expected = false;
    if (!target.busy.compare_exchange_strong(expected, true, std::memory_order_acq_rel)) {
        return fail("layer target is already rendering");
    }
    struct RenderGuard {
        hm::graphics::LayerRenderTarget &t;
        ~RenderGuard() { t.busy.store(false, std::memory_order_release); }
    } renderGuard {target};

    auto failClean = [&](const std::string &message) -> int {
        target.poisoned.store(false, std::memory_order_release);
        return fail(message);
    };

    void *poolCls = Cls("NSAutoreleasePool");
    struct AutoreleasePoolGuard {
        void *pool;
        ~AutoreleasePoolGuard() { if (pool) MsgVoid(pool, "drain"); }
    } poolGuard {poolCls ? Msg<void *>(Msg<void *>(poolCls, "alloc"), "init") : nullptr};
    if (!poolGuard.pool) {
        return failClean("could not create layer autorelease pool");
    }

    if (!target.queue) {
        target.queue = Msg<void *>(r.defaultDevice, "newCommandQueue");
        if (!target.queue || KindOf(target.queue) != FacadeKind::Queue) {
            target.queue = nullptr;
            return failClean("could not create real command queue");
        }
    }

    const uint64_t frameCount = target.frames.load(std::memory_order_relaxed);
    bool targetNeedsFullFrame = (frameCount < 2) || (output != nullptr);
    if (hm::probe::CurrentSession().guestSurfaceNeedsPresent.exchange(false, std::memory_order_acq_rel)) {
        targetNeedsFullFrame = true;
    }
    if (hm_gpu_glass_take_dirty()) {
        targetNeedsFullFrame = true;
    }
    bool geometryChanged = false;
    const bool needSharedForOutput =
        (target.texture && output != nullptr && TexStorage(target.texture, nullptr) != 0);
    if (!target.texture || target.width != width || target.height != height || needSharedForOutput) {
        if (needSharedForOutput) {
            static std::atomic<uint32_t> s_sharedRecreateLogs {0};
            const uint32_t n = s_sharedRecreateLogs.fetch_add(1, std::memory_order_relaxed);
            if (n < 8 || (n % 120) == 0) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
                    "Recreating CARenderer target %{public}ux%{public}u as StorageMode::Shared for CPU readback fallback",
                    width, height);
            }
        }
        targetNeedsFullFrame = true;
        geometryChanged = true;
        const uint64_t devH = HandleOf(r.defaultDevice);
        // Use device-local MTLStorageModePrivate (2) for direct Vulkan swapchain targets to
        // unlock AFBC lossless compression & optimal tiling on Maleoon 920C; fall back to
        // MTLStorageModeShared (0) only when CPU pixel readback is explicitly requested.
        static const bool forceSharedTarget = [] {
            const char *v = std::getenv("HM_CA_SHARED_TARGET");
            return v && v[0] == '1';
        }();
        const uint64_t storageMode =
            (!forceSharedTarget && t_swapchainPresentFn != nullptr && output == nullptr) ? 2ULL : 0ULL;
        // MTLTextureType2D = 2, MTLPixelFormatBGRA8Unorm = 80,
        // MTLTextureUsageShaderRead | MTLTextureUsageRenderTarget = 5,
        // Identity swizzle = (Red=2, Green=3, Blue=4, Alpha=5) -> 0x05040302U.
        const uint64_t texH = hm_metal_objc_device_new_texture_ex2(
            devH, width, height, 1, 1, 1, 1, 2, 5, 80, storageMode, 0x05040302U);
        if (!texH) {
            return failClean("could not create layer target texture: " + LastRustError());
        }
        hm_gpu_texture_register(texH, 0, width, height, 80);
        void *texture = MakeFacade(FacadeKind::Texture, texH, r.defaultDevice);
        if (!texture || KindOf(texture) != FacadeKind::Texture) {
            return failClean("could not wrap layer target texture facade");
        }
        CacheTexInfoOnHandle(texture, width, height, 1, 1, 1, 1, 2, 80, 5, storageMode);
        {
            std::lock_guard<std::mutex> lock(r.handleMutex);
            r.handles.at(texture).geometry = {
                width / logicalWidth, height / logicalHeight, width, height};
        }
        if (target.renderer) {
            MsgVoid(target.renderer, "setDestination:", texture);
        }
        void *previous = target.texture;
        target.texture = texture;
        target.width = width;
        target.height = height;
        target.textureCreates.fetch_add(1, std::memory_order_relaxed);
        if (previous) {
            MsgVoid(previous, "release");
        }
    }
    if (target.logicalWidth != logicalWidth || target.logicalHeight != logicalHeight) {
        geometryChanged = true;
    }
    if (geometryChanged && target.texture) {
        std::lock_guard<std::mutex> lock(r.handleMutex);
        if (auto it = r.handles.find(target.texture); it != r.handles.end()) {
            it->second.geometry = {
                width / logicalWidth, height / logicalHeight, width, height};
        }
    }

    if (!target.renderer) {
        targetNeedsFullFrame = true;
        void *dictCls = Cls("NSDictionary");
        void *caRendererCls = Cls("CARenderer");
        void *options = (dictCls && r.entries.rendererQueueKey)
            ? Msg<void *>(dictCls, "dictionaryWithObject:forKey:", target.queue, r.entries.rendererQueueKey)
            : nullptr;
        void *created = (caRendererCls && options)
            ? Msg<void *>(caRendererCls, "rendererWithMTLTexture:options:", target.texture, options)
            : nullptr;
        if (!created) {
            return failClean("could not create CARenderer for real layer");
        }
        target.renderer = Msg<void *>(created, "retain");
        if (!target.renderer) {
            return failClean("could not retain CARenderer");
        }
        target.rendererCreates.fetch_add(1, std::memory_order_relaxed);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "Created reusable CARenderer for standalone layer target %{public}ux%{public}u (logical %{public}.1fx%{public}.1f)",
            width, height, logicalWidth, logicalHeight);
    }

    void *renderer = target.renderer;
    (void)sceneContext;
    void *liveLayer = Msg<void *>(renderer, "layer");
    if (target.root != rootLayer || liveLayer != rootLayer) {
        targetNeedsFullFrame = true;
        MsgVoid(renderer, "setLayer:", rootLayer);
        target.root = rootLayer;
        target.context = Msg<void *>(rootLayer, "context");
    }
    if (target.logicalWidth != logicalWidth || target.logicalHeight != logicalHeight) {
        targetNeedsFullFrame = true;
        MsgVoid(renderer, "setBounds:", CGRect{{0.0, 0.0}, {logicalWidth, logicalHeight}});
        target.logicalWidth = logicalWidth;
        target.logicalHeight = logicalHeight;
    }

    if (void *txCls = Cls("CATransaction")) {
        MsgVoid(txCls, "flush");
    }

    static std::atomic<uint32_t> s_caDiagCount {0};
    const uint32_t diagIdx = s_caDiagCount.fetch_add(1, std::memory_order_relaxed);
    if (!hm::probe::CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire)) {
        const double displayScale = std::max(width / logicalWidth, height / logicalHeight);
        if (NormalizeStandaloneLayerContentsOrientation(rootLayer, displayScale, diagIdx) > 0) {
            targetNeedsFullFrame = true;
            if (void *txCls = Cls("CATransaction")) {
                MsgVoid(txCls, "flush");
            }
        }
    }

    hm::probe::SyncCurrentGuestX18();
    const double frameTime = r.entries.currentMediaTime();
    hm::probe::SyncCurrentGuestX18();

    static const bool skipCleanFrameEnabled = [] {
        const char *v = std::getenv("HM_CA_SKIP_CLEAN_FRAME");
        return !(v && v[0] == '0');
    }();
    static const bool partialUpdateEnabled = [] {
        const char *v = std::getenv("HM_CA_PARTIAL_UPDATE");
        return !(v && v[0] == '0');
    }();

    // Guard against a guest signal longjmping out mid-frame inside CARenderer.
    target.poisoned.store(true, std::memory_order_release);
    MsgVoid(renderer, "beginFrameAtTime:timeStamp:", frameTime, static_cast<void *>(nullptr));

    const CGRect naturalUpd = Msg<CGRect>(renderer, "updateBounds");
    const bool naturalEmpty =
        !std::isfinite(naturalUpd.size.width) || !std::isfinite(naturalUpd.size.height) ||
        naturalUpd.size.width <= 0.0 || naturalUpd.size.height <= 0.0;

    if (naturalEmpty && !targetNeedsFullFrame && t_layerRegionCount == 0 &&
            output == nullptr && skipCleanFrameEnabled) {
        MsgVoid(renderer, "endFrame");
        DrainReadyCommandBuffers();
        target.consecutiveAborts.store(0, std::memory_order_release);
        target.poisoned.store(false, std::memory_order_release);
        return 0;
    }

    bool usingPartialUpdate = false;
    if (t_layerRegions && t_layerRegionCount && !targetNeedsFullFrame) {
        const double pxScaleX = width / logicalWidth;
        const double pxScaleY = height / logicalHeight;
        for (size_t i = 0; i < t_layerRegionCount; ++i) {
            const uint32_t rx = t_layerRegions[i * 4 + 0];
            const uint32_t ry = t_layerRegions[i * 4 + 1];
            const uint32_t rw = t_layerRegions[i * 4 + 2];
            const uint32_t rh = t_layerRegions[i * 4 + 3];
            const CGRect logical {{rx / pxScaleX, ry / pxScaleY}, {rw / pxScaleX, rh / pxScaleY}};
            MsgVoid(renderer, "addUpdateRect:", logical);
        }
        usingPartialUpdate = true;
    } else if (!targetNeedsFullFrame && partialUpdateEnabled && !naturalEmpty) {
        const double updArea = naturalUpd.size.width * naturalUpd.size.height;
        const double fullArea = logicalWidth * logicalHeight;
        // On TBDR GPUs (Maleoon 920C), full-frame DontCare->Clear avoids DRAM tile load
        // and beats partial Load when >=70% of the screen is dirty.
        if (updArea >= fullArea * 0.70) {
            MsgVoid(renderer, "addUpdateRect:", CGRect{{0.0, 0.0}, {logicalWidth, logicalHeight}});
        } else {
            usingPartialUpdate = true;
        }
    } else {
        MsgVoid(renderer, "addUpdateRect:", CGRect{{0.0, 0.0}, {logicalWidth, logicalHeight}});
    }

    if (diagIdx == 0 || diagIdx == 1 || diagIdx == 10) {
        const CGRect upd = Msg<CGRect>(renderer, "updateBounds");
        const CGRect rb = Msg<CGRect>(rootLayer, "bounds");
        void *subs = Msg<void *>(rootLayer, "sublayers");
        const uint64_t subCnt = subs ? Msg<uint64_t>(subs, "count") : 0;
        void *rlCtx = Msg<void *>(rootLayer, "context");
        void *renLayer = Msg<void *>(renderer, "layer");
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "[DIAG#%{public}u] t=%{public}.3f upd=(%{public}.1f,%{public}.1f %{public}.1fx%{public}.1f) partial=%{public}d rootBounds=(%{public}.1fx%{public}.1f) subs=%{public}llu ctx=%{public}p renLayer=%{public}p match=%{public}d",
            diagIdx, frameTime, upd.origin.x, upd.origin.y, upd.size.width, upd.size.height,
            int(usingPartialUpdate), rb.size.width, rb.size.height, (unsigned long long)subCnt,
            rlCtx, renLayer, int(renLayer == rootLayer));
    }
    struct PartialTargetGuard {
        void *prev;
        explicit PartialTargetGuard(void *t) : prev(t_activePartialTarget) { t_activePartialTarget = t; }
        ~PartialTargetGuard() { t_activePartialTarget = prev; }
    } partialGuard {usingPartialUpdate ? target.texture : nullptr};
    MsgVoid(renderer, "render");
    MsgVoid(renderer, "endFrame");

    if (t_swapchainPresentFn != nullptr) {
        bool presented = false;
        {
            ScopedGuestWaitRelease wait;
            presented = t_swapchainPresentFn(
                HandleOf(r.defaultDevice), HandleOf(target.queue),
                HandleOf(target.texture), width, height);
        }
        DrainReadyCommandBuffers();
        if (!presented) {
            // CARenderer already rendered into `target.texture`; synchronize `target.queue`
            // so callers can fall back directly to `hm_ca_renderer_readback_texture` (code 2)
            // instead of discarding the Metal frame for software `renderInContext:`.
            if (uint64_t fence = hm_metal_objc_queue_command_buffer(HandleOf(target.queue))) {
                ScopedGuestWaitRelease wait;
                if (hm_metal_objc_command_buffer_commit(fence) == 0) {
                    const int32_t waitRc = hm_metal_objc_command_buffer_wait(fence, 60000);
                    if (waitRc != 0) {
                        static std::atomic<uint32_t> s_syncWaitFails {0};
                        const uint32_t n = s_syncWaitFails.fetch_add(1, std::memory_order_relaxed);
                        if (n < 8 || (n % 120) == 0) {
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                                "CARenderer fallback sync fence wait failed rc=%{public}d err=%{public}s",
                                waitRc, LastRustError().c_str());
                        }
                    }
                }
                hm_metal_objc_command_buffer_release(fence);
            }
            target.frames.fetch_add(1, std::memory_order_relaxed);
            target.consecutiveAborts.store(0, std::memory_order_release);
            target.poisoned.store(false, std::memory_order_release);
            static std::atomic<uint32_t> s_presentFailLogs {0};
            const uint32_t n = s_presentFailLogs.fetch_add(1, std::memory_order_relaxed);
            if (err && errLen) {
                const std::string message = "vulkan swapchain present failed";
                const size_t count = std::min(message.size(), errLen - 1);
                std::memcpy(err, message.data(), count);
                err[count] = '\0';
            }
            if (n < 8 || (n % 120) == 0) {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                    "CARenderer swapchain present failed (%{public}ux%{public}u); falling back to readback (rc=2)",
                    width, height);
            }
            return 2;
        }
    } else {
        constexpr int32_t kMTLCommandBufferStatusCompleted = 4;
        uint64_t fence = hm_metal_objc_queue_command_buffer(HandleOf(target.queue));
        if (!fence) {
            return failClean("could not create layer completion fence");
        }
        target.fencesCreated.fetch_add(1, std::memory_order_relaxed);
        struct FenceReleaseGuard {
            uint64_t &handle;
            hm::graphics::LayerRenderTarget &t;
            ~FenceReleaseGuard() {
                if (handle) {
                    hm_metal_objc_command_buffer_release(handle);
                    handle = 0;
                    t.fencesReleased.fetch_add(1, std::memory_order_relaxed);
                }
            }
        } fenceGuard {fence, target};

        int32_t commitRc = 0;
        int32_t waitRc = 0;
        int32_t statusRc = 0;
        {
            ScopedGuestWaitRelease wait;
            commitRc = hm_metal_objc_command_buffer_commit(fence);
            if (commitRc == 0) {
                waitRc = hm_metal_objc_command_buffer_wait(fence, 60000);
                statusRc = hm_metal_objc_command_buffer_status(fence);
            }
        }
        if (commitRc != 0 || waitRc != 0 || statusRc != kMTLCommandBufferStatusCompleted) {
            return failClean("layer fence commit/wait failed: " + LastRustError());
        }
        DrainReadyCommandBuffers();

        if (output) {
            HmMetalRegion reg {0, 0, 0, width, height, 1};
            const int32_t rbRc = hm_metal_objc_texture_get_bytes(
                HandleOf(target.texture), output, outputSize,
                static_cast<uint64_t>(width) * 4ULL,
                static_cast<uint64_t>(width) * 4ULL * height, &reg, 0, 0);
            if (rbRc != 0) {
                return failClean("layer texture readback failed: " + LastRustError());
            }
        }
    }

    target.frames.fetch_add(1, std::memory_order_relaxed);
    target.consecutiveAborts.store(0, std::memory_order_release);
    target.poisoned.store(false, std::memory_order_release);
    return 0;
}

int hm_ca_renderer_render_layer_region(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight, uint32_t rx, uint32_t ry, uint32_t rw, uint32_t rh,
    uint8_t *output, size_t outputSize, char *err, size_t errLen) {
    const uint32_t rect[4] = {rx, ry, rw, rh};
    t_layerRegions = (rw && rh) ? rect : nullptr;
    t_layerRegionCount = (rw && rh) ? 1 : 0;
    const int result = hm_ca_renderer_render_layer(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, output, outputSize, err, errLen);
    t_layerRegions = nullptr;
    t_layerRegionCount = 0;
    return result;
}

int hm_ca_renderer_render_layer_deferred(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight, void **outTex, char *err, size_t errLen) {
    if (outTex) *outTex = nullptr;
    const int result = hm_ca_renderer_render_layer(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, nullptr, 0, err, errLen);
    if (result == 0 && outTex && R().layerTarget.texture) {
        *outTex = Msg<void *>(R().layerTarget.texture, "retain");
    }
    return result;
}

int hm_ca_renderer_render_layer_to_swapchain_regions(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    const uint32_t *regions, size_t regionCount, HmVkSwapchainPresentFn presentFn,
    char *err, size_t errLen) {
    t_layerRegions = (regions && regionCount) ? regions : nullptr;
    t_layerRegionCount = (regions && regionCount) ? regionCount : 0;
    t_swapchainPresentFn = presentFn ? presentFn : &hm_harmony_surface_present_vk_texture;
    const int result = hm_ca_renderer_render_layer(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, nullptr, 0, err, errLen);
    t_swapchainPresentFn = nullptr;
    t_layerRegions = nullptr;
    t_layerRegionCount = 0;
    return result;
}

int hm_ca_renderer_render_layer_to_swapchain(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    HmVkSwapchainPresentFn presentFn, char *err, size_t errLen) {
    return hm_ca_renderer_render_layer_to_swapchain_regions(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, nullptr, 0, presentFn, err, errLen);
}

uint64_t hm_ca_renderer_create_readback_buffer(size_t byteSize) {
    const uint64_t dev = hm_metal_objc_get_shared_device();
    if (!dev) return 0;
    const uint64_t buf = hm_metal_objc_device_new_buffer(dev, nullptr, byteSize, 0);
    hm_metal_objc_device_release(dev);
    return buf;
}

int hm_ca_renderer_render_layer_to_buffer(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight, uint64_t dstBuffer, char *err, size_t errLen) {
    if (!dstBuffer) {
        if (err && errLen) std::snprintf(err, errLen, "invalid readback buffer");
        return 1;
    }
    const int result = hm_ca_renderer_render_layer(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, nullptr, 0, err, errLen);
    if (result != 0) return result;
    auto &target = R().layerTarget;
    if (!target.queue || !target.texture) return 1;
    const uint64_t copyCmd = hm_metal_objc_queue_command_buffer(HandleOf(target.queue));
    if (!copyCmd) return 1;
    const uint64_t bpr = static_cast<uint64_t>(width) * 4ULL;
    const uint64_t bpi = bpr * height;
    int32_t rc = hm_metal_objc_texture_copy_to_buffer_on_command_buffer(
        HandleOf(target.texture), dstBuffer, copyCmd, bpr, bpi);
    if (rc == 0) {
        ScopedGuestWaitRelease wait;
        rc = hm_metal_objc_command_buffer_commit(copyCmd);
        if (rc == 0) rc = hm_metal_objc_command_buffer_wait(copyCmd, 60000);
    }
    hm_metal_objc_command_buffer_release(copyCmd);
    return rc == 0 ? 0 : 1;
}

void hm_ca_renderer_abort_current_frame() {
    t_swapchainPresentFn = nullptr;
    t_layerRegions = nullptr;
    t_layerRegionCount = 0;
    t_activePartialTarget = nullptr;
    auto &r = R();
    auto &target = r.layerTarget;
    const bool wasBusy = target.busy.exchange(false, std::memory_order_release);
    const bool wasPoisoned = target.poisoned.load(std::memory_order_acquire);
    const uint32_t aborts = target.consecutiveAborts.fetch_add(1, std::memory_order_acq_rel) + 1;
    const bool hadRenderer = (target.renderer != nullptr);
    const uint32_t w = target.width;
    const uint32_t h = target.height;
    const uint64_t frames = target.frames.load(std::memory_order_relaxed);
    // If we siglongjmp'd out mid-frame inside CARenderer (wasPoisoned==true) or
    // faulted repeatedly before beginFrameAtTime:, QuartzCore's internal
    // dispatch_once/lock state on this thread may be permanently wedged.
    // Keep target.poisoned=true instead of leaking thousands of CARenderer
    // instances and re-faulting every frame.
    const bool keepPoisoned = wasPoisoned || aborts >= 2;
    if (keepPoisoned) {
        target.poisoned.store(true, std::memory_order_release);
    } else {
        target.poisoned.store(false, std::memory_order_release);
        target.renderer = nullptr;
        target.root = nullptr;
    }
    static std::atomic<uint32_t> s_abortLogs {0};
    const uint32_t n = s_abortLogs.fetch_add(1, std::memory_order_relaxed);
    if (n < 16 || (n % 120) == 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "hm_ca_renderer_abort_current_frame pid=%{public}u hadRenderer=%{public}d busy=%{public}d poisoned=%{public}d keepPoisoned=%{public}d aborts=%{public}u target=%{public}ux%{public}u frames=%{public}llu",
            CurrentPid(), int(hadRenderer), int(wasBusy), int(wasPoisoned), int(keepPoisoned), aborts, w, h,
            static_cast<unsigned long long>(frames));
    }
}

bool hm_ca_renderer_is_poisoned() {
    return R().layerTarget.poisoned.load(std::memory_order_acquire);
}

size_t hm_ca_renderer_restore_standalone_orientation(void *rootLayer) {
    if (!rootLayer || hm::probe::CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire)) {
        return 0;
    }
    return RestoreStandaloneLayerContentsOrientation(rootLayer);
}

bool hm_ca_renderer_present_current_target_to_swapchain(uint32_t width, uint32_t height,
    HmVkSwapchainPresentFn presentFn) {
    if (!presentFn || !width || !height) return false;
    auto &r = R();
    auto &target = r.layerTarget;
    if (!r.defaultDevice || !target.queue || !target.texture ||
            target.width != width || target.height != height) {
        return false;
    }
    const uint64_t devH = HandleOf(r.defaultDevice);
    const uint64_t queueH = HandleOf(target.queue);
    const uint64_t texH = HandleOf(target.texture);
    if (!devH || !queueH || !texH) return false;
    ScopedGuestWaitRelease wait;
    return presentFn(devH, queueH, texH, width, height);
}

int hm_ca_renderer_readback_texture(void *tex, uint8_t *out, size_t outLen, uint32_t w, uint32_t h) {
    if (!out || !w || !h) return -1;
    void *src = tex ? tex : R().layerTarget.texture;
    if (!src) return -1;
    uint64_t th = HandleOf(src);
    if (!th && tex) th = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(tex));
    if (!th) return -1;
    HmMetalRegion reg {0, 0, 0, w, h, 1};
    const int rc = hm_metal_objc_texture_get_bytes(th, out, outLen, w * 4ULL, w * 4ULL * h, &reg, 0, 0);
    if (rc != 0) {
        static std::atomic<uint32_t> s_rbLogs {0};
        const uint32_t n = s_rbLogs.fetch_add(1, std::memory_order_relaxed);
        if (n < 16 || (n % 120) == 0) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "hm_ca_renderer_readback_texture failed rc=%{public}d %{public}ux%{public}u outLen=%{public}zu err=%{public}s",
                rc, w, h, outLen, LastRustError().c_str());
        }
    }
    return rc;
}
int hm_ca_renderer_readback_texture_strided(void *tex, uint8_t *out, size_t outLen, uint32_t w, uint32_t h, uint32_t stride) {
    if (!out || !w || !h || !stride) return -1;
    void *src = tex ? tex : R().layerTarget.texture;
    if (!src) return -1;
    uint64_t th = HandleOf(src);
    if (!th && tex) th = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(tex));
    if (!th) return -1;
    HmMetalRegion reg {0, 0, 0, w, h, 1};
    const int rc = hm_metal_objc_texture_get_bytes(th, out, outLen, stride, uint64_t(stride) * h, &reg, 0, 0);
    if (rc != 0) {
        static std::atomic<uint32_t> s_rbStridedLogs {0};
        const uint32_t n = s_rbStridedLogs.fetch_add(1, std::memory_order_relaxed);
        if (n < 16 || (n % 120) == 0) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
                "hm_ca_renderer_readback_texture_strided failed rc=%{public}d %{public}ux%{public}u stride=%{public}u outLen=%{public}zu err=%{public}s",
                rc, w, h, stride, outLen, LastRustError().c_str());
        }
    }
    return rc;
}
void hm_ca_renderer_release_texture(void *tex) {
    if (tex) MsgVoid(tex, "release");
}

void hm_metal_objc_gpu_pid_stats_delta(char *buf, size_t cap) {
    if (!buf || cap == 0) return;
    buf[0] = '\0';
    struct Entry { uint32_t pid, c, p, d; uint64_t wUs; };
    Entry active[kGpuPidSlots];
    size_t n = 0;
    for (size_t i = 0; i < kGpuPidSlots; ++i) {
        const uint32_t pid = g_gpuPidSlots[i].pid.load(std::memory_order_relaxed);
        if (!pid) continue;
        const uint32_t c = g_gpuPidSlots[i].commits.exchange(0, std::memory_order_relaxed);
        const uint32_t p = g_gpuPidSlots[i].passes.exchange(0, std::memory_order_relaxed);
        const uint32_t d = g_gpuPidSlots[i].draws.exchange(0, std::memory_order_relaxed);
        const uint64_t w = g_gpuPidSlots[i].waitUs.exchange(0, std::memory_order_relaxed);
        if (c || p || d || w) {
            active[n++] = Entry{pid, c, p, d, w};
        }
    }
    std::sort(active, active + n, [](const Entry &a, const Entry &b) {
        if (a.p != b.p) return a.p > b.p;
        if (a.d != b.d) return a.d > b.d;
        return a.c > b.c;
    });
    size_t pos = 0;
    const size_t limit = n < 4 ? n : 4;
    for (size_t i = 0; i < limit && pos + 1 < cap; ++i) {
        const int written = std::snprintf(
            buf + pos, cap - pos, "%s%u:%u/%u/%u/%llums",
            i ? " " : "",
            active[i].pid, active[i].c, active[i].p, active[i].d,
            (unsigned long long)(active[i].wUs / 1000ULL));
        if (written <= 0) break;
        pos += static_cast<size_t>(written);
        if (pos >= cap) pos = cap - 1;
    }
    const uint64_t encMs = g_bbEncUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t encRustMs = g_bbEncRustUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t drawMs = g_bbDrawUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t endMs = g_bbEndUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t comMs = g_bbCommitUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t setMs = g_bbSetUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t resTexMs = g_bbResTexUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t resIosurfMs = g_bbResIosurfUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t resBufMs = g_bbResBufUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t resPipeMs = g_bbResPipeUs.exchange(0, std::memory_order_relaxed) / 1000ULL;
    const uint64_t resMs = resTexMs + resIosurfMs + resBufMs + resPipeMs;
    if ((encMs || drawMs || endMs || comMs || setMs || resMs) && pos + 1 < cap) {
        const int w = std::snprintf(buf + pos, cap - pos, "%sbbMs(e=%llu/%llu d=%llu n=%llu c=%llu s=%llu r=%llu)",
            pos ? " " : "",
            (unsigned long long)encMs, (unsigned long long)encRustMs,
            (unsigned long long)drawMs,
            (unsigned long long)endMs, (unsigned long long)comMs,
            (unsigned long long)setMs, (unsigned long long)resMs);
        if (w > 0) pos = std::min(cap - 1, pos + static_cast<size_t>(w));
    }
    if (resMs >= 50) {
        static std::atomic<uint32_t> s_resSpikeLogs {0};
        if (s_resSpikeLogs.fetch_add(1, std::memory_order_relaxed) < 20) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosM2vPerf",
                "[TUNE] bb_res_spike total=%{public}llums tex=%{public}llums iosurf=%{public}llums buf=%{public}llums pipe=%{public}llums",
                (unsigned long long)resMs,
                (unsigned long long)resTexMs,
                (unsigned long long)resIosurfMs,
                (unsigned long long)resBufMs,
                (unsigned long long)resPipeMs);
        }
    }
    extern size_t hm_metal_objc_work_counts_delta(char *buf, size_t cap);
    if (encMs >= 10) {
        char wcBuf[256] {};
        if (hm_metal_objc_work_counts_delta(wcBuf, sizeof(wcBuf)) > 0) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosM2vPerf", "M2vCounts %{public}s", wcBuf);
        }
    }
    extern void hm_swapchain_timing_delta(uint64_t *out_fence_us, uint64_t *out_sched_us, uint64_t *out_acq_us, uint64_t *out_count);
    uint64_t swF = 0, swS = 0, swA = 0, swCnt = 0;
    hm_swapchain_timing_delta(&swF, &swS, &swA, &swCnt);
    if (swCnt && pos + 1 < cap) {
        std::snprintf(buf + pos, cap - pos, "%ssw=%llu/%llu/%llu",
            pos ? " " : "",
            (unsigned long long)swF, (unsigned long long)swS, (unsigned long long)swA);
    }
}

} // extern "C"
