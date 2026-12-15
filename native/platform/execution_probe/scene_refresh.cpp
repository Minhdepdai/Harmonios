#include "scene.h"
#include "webkit_bridge.h"
#include "jsvm_bridge.h"
#include "kit_bridges.h"
#include "../guest_registry.h"
#include "harmony_surface.h"
#include "harmony_surface_state.h"
#include "ca_layer_renderer.h"
#include "ca_renderer_state.h"
#include "ca_context_registry.h"
#include "bgra_frame.h"
#include "frame_diagnostics.h"
#include "render_performance.h"
#include <cstdio>
#include <algorithm>
#include <chrono>

extern "C" int hm_ca_renderer_render_layer_region(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight, uint8_t *output, size_t outputSize, char *error, size_t errorSize,
    uint32_t regionCount, const uint32_t *regions);
extern "C" int hm_ca_renderer_render_layer_deferred(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    char *error, size_t errorSize, void **outTexture, void **outCopyBuffer);
using HmVkSwapchainPresentFn = bool (*)(uint64_t device, uint64_t queue,
    uint64_t texture, uint32_t width, uint32_t height);
extern "C" int hm_ca_renderer_render_layer_to_swapchain(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    HmVkSwapchainPresentFn presentFn, char *error, size_t errorSize);
extern "C" int hm_ca_renderer_render_layer_to_swapchain_regions(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    HmVkSwapchainPresentFn presentFn, uint32_t regionCount, const uint32_t *regions,
    char *error, size_t errorSize);
extern "C" uint64_t hm_ca_renderer_create_readback_buffer(size_t byteSize);
extern "C" int hm_ca_renderer_render_layer_to_buffer(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    uint64_t dstBuffer, uint32_t dstStride, char *error, size_t errorSize, void **outCopyBuffer);
extern "C" bool hm_ca_renderer_flush_metal_layers();
extern "C" bool hm_ca_renderer_supports_native_liquid_glass();
extern "C" int hm_ca_renderer_readback_texture(void *texture, uint8_t *output,
    size_t outputSize, uint32_t width, uint32_t height);
extern "C" int hm_ca_renderer_readback_texture_strided(void *texture, uint8_t *output,
    size_t outputSize, uint32_t width, uint32_t height, uint32_t rowStride);
extern "C" void hm_ca_renderer_release_texture(void *texture);
// Rust C ABI from runtime/src/metal_objc.rs. The presenter worker waits for
// the copy that produced the frame before it reads the pixels back.
extern "C" int32_t hm_metal_objc_command_buffer_wait(uint64_t command_buffer, uint64_t timeout_ms);
extern "C" void hm_metal_objc_command_buffer_release(uint64_t command_buffer);
extern "C" void *hm_metal_objc_buffer_contents(uint64_t buffer);
extern "C" void hm_metal_objc_buffer_release(uint64_t buffer);
#include <mutex>
#include <unordered_map>
#include <unordered_set>
#include <atomic>
#include <cmath>
#include <cstdlib>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {
using namespace hm::graphics;

RenderPerformanceMode ScenePerformanceMode()
{
    // The tool writes this control in the debug app's shared private files.
    // Read once per process so each cold run uses a single experiment mode.
    static const auto mode = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-performance", "r");
        if (!file) return RenderPerformanceMode::off;
        char value[32] {};
        const int read = std::fscanf(file, "%31s", value);
        std::fclose(file);
        if (read != 1) return RenderPerformanceMode::off;
        if (std::strcmp(value, "baseline") == 0) return RenderPerformanceMode::baseline;
        if (std::strcmp(value, "skip-layer-layout") == 0) return RenderPerformanceMode::skipLayerLayout;
        if (std::strcmp(value, "skip-layer-display") == 0) return RenderPerformanceMode::skipLayerDisplay;
        return RenderPerformanceMode::off;
    }();
    return mode;
}

struct ScenePerformanceScope {
    RenderPerformanceFrame *previous = activeRenderPerformance;
    RenderPerformanceFrame frame;

    explicit ScenePerformanceScope(const GuestSessionState &session)
        : frame {session.logicalPid, session.g_guestBegin, 0, ScenePerformanceMode()}
    {
        if (frame.mode == RenderPerformanceMode::off) return;
        static std::atomic<unsigned long long> nextId {1};
        frame.id = nextId.fetch_add(1, std::memory_order_relaxed);
        activeRenderPerformance = &frame;
    }

    ~ScenePerformanceScope()
    {
        activeRenderPerformance = previous;
        if (!frame.id) return;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPerf",
            "frame_id=%{public}llu pid=%{public}d tid=%{public}ld guest=%{public}llu cache_base=%{public}llx mode=%{public}d layoutIfNeeded_count=%{public}llu layoutIfNeeded_total_ns=%{public}llu displayIfNeeded_count=%{public}llu displayIfNeeded_total_ns=%{public}llu",
            frame.id, getpid(), syscall(SYS_gettid), (unsigned long long)frame.guest,
            (unsigned long long)frame.cacheBase, static_cast<int>(frame.mode),
            (unsigned long long)frame.layoutCount, (unsigned long long)frame.layoutNs,
            (unsigned long long)frame.displayCount, (unsigned long long)frame.displayNs);
    }
};

class WithoutLayerActions {
public:
    explicit WithoutLayerActions(GuestSceneCalls &calls)
        : calls_(calls), transaction_(calls.getClass("CATransaction"))
    {
        calls_.callObject(transaction_, "begin");
        calls_.callObjects(transaction_, "setDisableActions:", reinterpret_cast<void *>(1));
    }

    ~WithoutLayerActions() { calls_.callObject(transaction_, "commit"); }

private:
    GuestSceneCalls &calls_;
    void *transaction_;
};

void *SceneGraphicsSymbol(const char *name)
{
    static thread_local std::unordered_map<const char *, void *> cache;
    const auto it = cache.find(name);
    if (it != cache.end()) return it->second;
    using Dlsym = void *(*)(void *, const char *);
    static thread_local Dlsym dlsym = nullptr;
    if (!dlsym) dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    void *sym = dlsym ? dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name) : nullptr;
    if (sym) cache.emplace(name, sym);
    return sym;
}

const char preparedImageKey = 0;
const char preparedImageHashKey = 0;
const char kOrigFillColorKey = 0;
const char kLastAppliedFillColorKey = 0;
const char kOrigMultiplyColorKey = 0;
const char kLastAppliedMultiplyColorKey = 0;
const char kPendingColorMatrixKey = 0;
const char kAppliedColorMatrixHashKey = 0;
const char kSavedSdfKindKey = 0;
const char kSavedSdfTintKey = 0;
const char kGlassProxyContainerKey = 0;
const char kGlassProxyHashKey = 0;
const char kBackdropHashKey = 0;
const char kShapeRasterImageKey = 0;
const char kShapeRasterPathKey = 0;
const char kShapeRasterFillKey = 0;
const char kShapeRasterStrokeKey = 0;

struct GuestColorMatrix {
    float m[20];
};

struct GlassRGBA {
    float r = 0, g = 0, b = 0, a = 0;
};

bool IsModernSwitch(const char *delegateClass)
{
    return delegateClass && std::strcmp(delegateClass, "UISwitchModernVisualElement") == 0;
}

void *CreateSRGBColor(float r, float g, float b, float a)
{
    using CreateSRGB = void *(*)(double, double, double, double);
    static thread_local CreateSRGB createSRGB = nullptr;
    if (!createSRGB) createSRGB = reinterpret_cast<CreateSRGB>(SceneGraphicsSymbol("CGColorCreateSRGB"));
    if (createSRGB) {
        return createSRGB(std::clamp(r, 0.0f, 1.0f), std::clamp(g, 0.0f, 1.0f),
            std::clamp(b, 0.0f, 1.0f), std::clamp(a, 0.0f, 1.0f));
    }
    using CreateCS = void *(*)();
    using CreateCol = void *(*)(void *, const double *);
    using ReleaseFn = void (*)(void *);
    const auto createCS = reinterpret_cast<CreateCS>(SceneGraphicsSymbol("CGColorSpaceCreateDeviceRGB"));
    const auto createCol = reinterpret_cast<CreateCol>(SceneGraphicsSymbol("CGColorCreate"));
    const auto release = reinterpret_cast<ReleaseFn>(SceneGraphicsSymbol("CFRelease"));
    if (!createCS || !createCol || !release) return nullptr;
    void *cs = createCS();
    if (!cs) return nullptr;
    const double comps[4] {
        std::clamp(r, 0.0f, 1.0f), std::clamp(g, 0.0f, 1.0f),
        std::clamp(b, 0.0f, 1.0f), std::clamp(a, 0.0f, 1.0f)
    };
    void *col = createCol(cs, comps);
    release(cs);
    return col;
}

bool ReadCGColorRGBA(void *cgColor, float &r, float &g, float &b, float &a)
{
    if (!cgColor) return false;
    using GetComp = const double *(*)(void *);
    using GetNumComp = size_t (*)(void *);
    static thread_local GetComp getComp = nullptr;
    static thread_local GetNumComp getNum = nullptr;
    if (!getComp) getComp = reinterpret_cast<GetComp>(SceneGraphicsSymbol("CGColorGetComponents"));
    if (!getNum) getNum = reinterpret_cast<GetNumComp>(SceneGraphicsSymbol("CGColorGetNumberOfComponents"));
    if (!getComp || !getNum) return false;
    const size_t n = getNum(cgColor);
    const double *c = getComp(cgColor);
    if (!c || n == 0) return false;
    if (n >= 4) {
        r = static_cast<float>(c[0]); g = static_cast<float>(c[1]);
        b = static_cast<float>(c[2]); a = static_cast<float>(c[3]);
        return true;
    }
    if (n == 2) {
        r = g = b = static_cast<float>(c[0]); a = static_cast<float>(c[1]);
        return true;
    }
    r = g = b = static_cast<float>(c[0]); a = 1.0f;
    return true;
}

bool ExtractColorMatrixFromFilters(GuestSceneCalls &calls, void *filters, GuestColorMatrix &outMat,
    bool &hasGlassBackground, bool &hasVibrantMatrix, bool *outHasUnsupported = nullptr)
{
    hasGlassBackground = false;
    hasVibrantMatrix = false;
    if (outHasUnsupported) *outHasUnsupported = false;
    if (!filters) return false;
    const unsigned long count = calls.callCount(filters, "count");
    if (!count) return false;
    bool found = false;
    void *kMatrix = nullptr;
    for (unsigned long i = 0; i < count && i < 8; ++i) {
        void *flt = calls.callObjects(filters, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
        if (!flt) continue;
        void *typeObj = calls.lookup(flt, "type") ? calls.callObject(flt, "type") : nullptr;
        const char *typeStr = (typeObj && calls.lookup(typeObj, "UTF8String"))
            ? reinterpret_cast<const char *>(calls.callObject(typeObj, "UTF8String")) : nullptr;
        if (!typeStr) continue;
        if (std::strcmp(typeStr, "glassBackground") == 0) {
            hasGlassBackground = true;
            continue;
        }
        if (std::strcmp(typeStr, "gaussianBlur") == 0 ||
            std::strcmp(typeStr, "variableBlur") == 0 ||
            std::strcmp(typeStr, "dropShadow") == 0 ||
            std::strcmp(typeStr, "luminanceCurveMap") == 0 ||
            std::strcmp(typeStr, "luminanceMap") == 0 ||
            std::strcmp(typeStr, "luminanceToAlpha") == 0 ||
            std::strcmp(typeStr, "luminanceCompression") == 0 ||
            std::strcmp(typeStr, "colorSaturate") == 0 ||
            std::strcmp(typeStr, "edrGain") == 0) {
            if (outHasUnsupported) *outHasUnsupported = true;
            continue;
        }
        if (std::strcmp(typeStr, "vibrantColorMatrix") == 0 || std::strcmp(typeStr, "colorMatrix") == 0) {
            if (!kMatrix) {
                kMatrix = calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
                    const_cast<char *>("inputColorMatrix"));
            }
            void *val = (kMatrix && calls.lookup(flt, "valueForKey:"))
                ? calls.callObjects(flt, "valueForKey:", kMatrix) : nullptr;
            if (val && calls.lookup(val, "getValue:")) {
                using GetVal = void (*)(void *, void *, void *);
                reinterpret_cast<GetVal>(calls.lookup(val, "getValue:"))(val, calls.selector("getValue:"), &outMat);
                found = true;
                if (std::strcmp(typeStr, "vibrantColorMatrix") == 0) hasVibrantMatrix = true;
            }
        }
    }
    return found;
}

void *GetAssociatedObj(void *obj, const void *key)
{
    static thread_local auto get = reinterpret_cast<void *(*)(void *, const void *)>(
        SceneGraphicsSymbol("objc_getAssociatedObject"));
    return (get && obj) ? get(obj, key) : nullptr;
}

void SetAssociatedObj(void *obj, const void *key, void *val, uintptr_t policy = 1 /* OBJC_ASSOCIATION_RETAIN_NONATOMIC */)
{
    static thread_local auto set = reinterpret_cast<void (*)(void *, const void *, void *, uintptr_t)>(
        SceneGraphicsSymbol("objc_setAssociatedObject"));
    if (set && obj) set(obj, key, val, policy);
}

void *MakeNSDataCopy(GuestSceneCalls &calls, const void *bytes, size_t len)
{
    using Fn = void *(*)(void *, void *, const void *, unsigned long);
    void *cls = calls.getClass("NSData");
    const auto fn = reinterpret_cast<Fn>(calls.lookup(cls, "dataWithBytes:length:"));
    return fn ? fn(cls, calls.selector("dataWithBytes:length:"), bytes, len) : nullptr;
}

bool ReadNSDataBytes(GuestSceneCalls &calls, void *nsData, void *out, size_t expectedLen)
{
    if (!nsData) return false;
    if (calls.callCount(nsData, "length") != expectedLen) return false;
    const void *p = calls.callObject(nsData, "bytes");
    if (!p) return false;
    std::memcpy(out, p, expectedLen);
    return true;
}

void ApplyMatrixToPixelsBGRA(uint8_t *pixels, size_t width, size_t height, const GuestColorMatrix &mat)
{
    if (!pixels || !width || !height) return;
    const float *m = mat.m;
    const size_t total = width * height;
    for (size_t i = 0; i < total; ++i) {
        uint8_t *px = pixels + i * 4;
        const uint8_t a8 = px[3];
        if (a8 == 0) continue;
        const float a = a8 * (1.0f / 255.0f);
        const float invA = 1.0f / a;
        const float r = px[2] * (1.0f / 255.0f) * invA;
        const float g = px[1] * (1.0f / 255.0f) * invA;
        const float b = px[0] * (1.0f / 255.0f) * invA;
        const float nr = std::clamp(m[0] * r + m[1] * g + m[2] * b + m[3] * a + m[4], 0.0f, 1.0f);
        const float ng = std::clamp(m[5] * r + m[6] * g + m[7] * b + m[8] * a + m[9], 0.0f, 1.0f);
        const float nb = std::clamp(m[10] * r + m[11] * g + m[12] * b + m[13] * a + m[14], 0.0f, 1.0f);
        const float na = std::clamp(m[15] * r + m[16] * g + m[17] * b + m[18] * a + m[19], 0.0f, 1.0f);
        px[3] = static_cast<uint8_t>(std::lround(na * 255.0f));
        px[0] = static_cast<uint8_t>(std::lround(nb * na * 255.0f));
        px[1] = static_cast<uint8_t>(std::lround(ng * na * 255.0f));
        px[2] = static_cast<uint8_t>(std::lround(nr * na * 255.0f));
    }
}

void ApplyVibrantMatrixToLayer(GuestSceneCalls &calls, void *layer, const GuestColorMatrix &mat, int depth = 0)
{
    if (!layer || depth > 6) return;
    // 1. CAShapeLayer (e.g. SwiftUI.ColorShapeLayer for SF Symbol shapes):
    //    transform fillColor directly without double-applying across frames.
    if (calls.lookup(layer, "fillColor") && calls.lookup(layer, "setFillColor:")) {
        void *curFill = calls.callObject(layer, "fillColor");
        if (!curFill) curFill = GetAssociatedObj(layer, &kShapeRasterFillKey);
        void *lastApplied = GetAssociatedObj(layer, &kLastAppliedFillColorKey);
        void *origFill = GetAssociatedObj(layer, &kOrigFillColorKey);
        if (!origFill || (curFill && curFill != lastApplied)) {
            origFill = curFill;
            SetAssociatedObj(layer, &kOrigFillColorKey, origFill, 1);
        }
        float r = 0, g = 0, b = 0, a = 0;
        if (ReadCGColorRGBA(origFill, r, g, b, a)) {
            const float *m = mat.m;
            const float nr = std::clamp(m[0] * r + m[1] * g + m[2] * b + m[3] * a + m[4], 0.0f, 1.0f);
            const float ng = std::clamp(m[5] * r + m[6] * g + m[7] * b + m[8] * a + m[9], 0.0f, 1.0f);
            const float nb = std::clamp(m[10] * r + m[11] * g + m[12] * b + m[13] * a + m[14], 0.0f, 1.0f);
            const float na = std::clamp(m[15] * r + m[16] * g + m[17] * b + m[18] * a + m[19], 0.0f, 1.0f);
            if (void *newCol = CreateSRGBColor(nr, ng, nb, na)) {
                WithoutLayerActions actions(calls);
                calls.callObjects(layer, "setFillColor:", newCol);
                SetAssociatedObj(layer, &kLastAppliedFillColorKey, newCol, 1);
                if (const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease")))
                    rel(newCol);
            }
        }
        return;
    }

    // 2. Container layer without own contents (e.g. _UIMultiLayer on UIImageView /
    //    _UITabButton.Label / navigation bar buttons): propagate the color matrix
    //    to child leaf layers so stripped container vibrantColorMatrix still tints
    //    the actual glyph/text sublayers.
    void *subs = calls.callObject(layer, "sublayers");
    const unsigned long sc = subs ? calls.callCount(subs, "count") : 0;
    void *ownContents = calls.callObject(layer, "contents");
    if (!ownContents && sc > 0) {
        for (unsigned long i = 0; i < sc && i < 16; ++i) {
            void *sub = calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
            if (sub) ApplyVibrantMatrixToLayer(calls, sub, mat, depth + 1);
        }
        return;
    }

    // 3. Leaf layer with contentsMultiplyColor (e.g. template SF Symbols /
    //    SwiftUI.ImageLayer / UIImageView tint): transform contentsMultiplyColor
    //    directly without double-applying, which works for CGImage & IOSurface alike.
    if (calls.lookup(layer, "contentsMultiplyColor") && calls.lookup(layer, "setContentsMultiplyColor:")) {
        void *curMul = calls.callObject(layer, "contentsMultiplyColor");
        if (curMul) {
            void *lastApplied = GetAssociatedObj(layer, &kLastAppliedMultiplyColorKey);
            void *origMul = GetAssociatedObj(layer, &kOrigMultiplyColorKey);
            if (!origMul || curMul != lastApplied) {
                origMul = curMul;
                SetAssociatedObj(layer, &kOrigMultiplyColorKey, origMul, 1);
            }
            float r = 0, g = 0, b = 0, a = 0;
            if (ReadCGColorRGBA(origMul, r, g, b, a)) {
                const float *m = mat.m;
                const float nr = std::clamp(m[0] * r + m[1] * g + m[2] * b + m[3] * a + m[4], 0.0f, 1.0f);
                const float ng = std::clamp(m[5] * r + m[6] * g + m[7] * b + m[8] * a + m[9], 0.0f, 1.0f);
                const float nb = std::clamp(m[10] * r + m[11] * g + m[12] * b + m[13] * a + m[14], 0.0f, 1.0f);
                const float na = std::clamp(m[15] * r + m[16] * g + m[17] * b + m[18] * a + m[19], 0.0f, 1.0f);
                if (void *newCol = CreateSRGBColor(nr, ng, nb, na)) {
                    WithoutLayerActions actions(calls);
                    calls.callObjects(layer, "setContentsMultiplyColor:", newCol);
                    SetAssociatedObj(layer, &kLastAppliedMultiplyColorKey, newCol, 1);
                    if (const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease")))
                        rel(newCol);
                    return;
                }
            }
        }
    }

    // 4. Bitmap/text drawing layer (e.g. SwiftUI.CGDrawingLayer, UILabel):
    //    store matrix for RasterizeBackingStore to bake once into the cached CGImage.
    const uint64_t matHash = hm_frame_fnv1a_64(reinterpret_cast<const uint8_t *>(&mat), sizeof(mat));
    if (void *existing = GetAssociatedObj(layer, &kPendingColorMatrixKey)) {
        GuestColorMatrix prev {};
        if (ReadNSDataBytes(calls, existing, &prev, sizeof(prev)) &&
                std::memcmp(&prev, &mat, sizeof(mat)) == 0) {
            return;
        }
    }
    if (void *data = MakeNSDataCopy(calls, &mat, sizeof(mat))) {
        SetAssociatedObj(layer, &kPendingColorMatrixKey, data, 1);
    }
    uint64_t appliedHash = 0;
    if (void *ah = GetAssociatedObj(layer, &kAppliedColorMatrixHashKey)) {
        ReadNSDataBytes(calls, ah, &appliedHash, sizeof(appliedHash));
    }
    if (appliedHash != matHash) {
        // Trigger one-time re-rasterization if contents was already cached before matrix arrived.
        SetAssociatedObj(layer, &preparedImageKey, nullptr, 1);
    }
}

bool ReadPendingColorMatrix(GuestSceneCalls &calls, void *layer, GuestColorMatrix &outMat, uint64_t &outHash, bool &outUnapplied)
{
    void *data = GetAssociatedObj(layer, &kPendingColorMatrixKey);
    if (!data || !ReadNSDataBytes(calls, data, &outMat, sizeof(outMat))) return false;
    outHash = hm_frame_fnv1a_64(reinterpret_cast<const uint8_t *>(&outMat), sizeof(outMat));
    uint64_t appliedHash = 0;
    if (void *ah = GetAssociatedObj(layer, &kAppliedColorMatrixHashKey)) {
        ReadNSDataBytes(calls, ah, &appliedHash, sizeof(appliedHash));
    }
    outUnapplied = (appliedHash != outHash);
    return true;
}

const char kGlassIdKey = 0;

void *GetGlassSentinelImage(uint8_t glassId)
{
    if (glassId == 0 || glassId > 254) return nullptr;
    static std::mutex sentinelMutex;
    static std::unordered_map<uint64_t, std::array<void *, 256>> cachedImagesByGuest;
    std::lock_guard<std::mutex> lock(sentinelMutex);
    auto &cachedImages = cachedImagesByGuest[CurrentSession().g_guestBegin];
    if (cachedImages[glassId]) return cachedImages[glassId];

    using CreateCS = void *(*)();
    using CreateCtx = void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t);
    using CreateImg = void *(*)(void *);
    using ReleaseFn = void (*)(void *);
    const auto createCS = reinterpret_cast<CreateCS>(SceneGraphicsSymbol("CGColorSpaceCreateDeviceRGB"));
    const auto createCtx = reinterpret_cast<CreateCtx>(SceneGraphicsSymbol("CGBitmapContextCreate"));
    const auto createImg = reinterpret_cast<CreateImg>(SceneGraphicsSymbol("CGBitmapContextCreateImage"));
    const auto release = reinterpret_cast<ReleaseFn>(SceneGraphicsSymbol("CFRelease"));
    if (!createCS || !createCtx || !createImg || !release) return nullptr;

    void *cs = createCS();
    if (!cs) return nullptr;
    uint8_t pixels[16];
    for (int p = 0; p < 4; ++p) {
        pixels[p * 4 + 0] = 0x48;
        pixels[p * 4 + 1] = 0x4D;
        pixels[p * 4 + 2] = glassId;
        pixels[p * 4 + 3] = 0xFF;
    }
    void *ctx = createCtx(pixels, 2, 2, 8, 8, cs, 1 /* kCGImageAlphaPremultipliedLast */);
    release(cs);
    if (!ctx) return nullptr;
    void *img = createImg(ctx);
    release(ctx);
    if (img) cachedImages[glassId] = img;
    return img;
}

bool SyncHostedLayerContents(GuestSceneCalls &calls, void *layer)
{
    if (!layer) return false;
    const uint32_t contextId = static_cast<uint32_t>(calls.callCount(layer, "contextId"));
    if (!contextId) return false;

    static thread_local uint64_t cacheGuestBegin = 0;
    static thread_local std::unordered_map<void *, uint64_t> lastHostedGeneration;
    const uint64_t guestBegin = CurrentSession().g_guestBegin;
    if (cacheGuestBegin != guestBegin) {
        cacheGuestBegin = guestBegin;
        lastHostedGeneration.clear();
    }

    const uint64_t knownGen = lastHostedGeneration[layer];
    hm::graphics::CaHostedSurfaceSnapshot snap;
    if (!hm::graphics::hm_ca_context_snapshot(contextId, knownGen, snap)) {
        return false;
    }
    if (!snap.width || !snap.height || snap.bgraPixels.empty()) return false;

    using CreateCS = void *(*)();
    using CreateCtx = void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t);
    using GetData = void *(*)(void *);
    using CreateImg = void *(*)(void *);
    using ReleaseFn = void (*)(void *);
    const auto createCS = reinterpret_cast<CreateCS>(SceneGraphicsSymbol("CGColorSpaceCreateDeviceRGB"));
    const auto createCtx = reinterpret_cast<CreateCtx>(SceneGraphicsSymbol("CGBitmapContextCreate"));
    const auto getData = reinterpret_cast<GetData>(SceneGraphicsSymbol("CGBitmapContextGetData"));
    const auto createImg = reinterpret_cast<CreateImg>(SceneGraphicsSymbol("CGBitmapContextCreateImage"));
    const auto release = reinterpret_cast<ReleaseFn>(SceneGraphicsSymbol("CFRelease"));
    if (!createCS || !createCtx || !getData || !createImg || !release) return false;

    void *cs = createCS();
    if (!cs) return false;
    const size_t stride = static_cast<size_t>(snap.width) * 4u;
    // kCGBitmapByteOrder32Little (0x2000) | kCGImageAlphaPremultipliedFirst (0x2) = BGRA8 premultiplied
    void *ctx = createCtx(nullptr, snap.width, snap.height, 8, stride, cs, 0x2002u);
    release(cs);
    if (!ctx) return false;
    void *dst = getData(ctx);
    if (dst) {
        const size_t copyBytes = std::min(snap.bgraPixels.size(), stride * snap.height);
        std::memcpy(dst, snap.bgraPixels.data(), copyBytes);
    }
    void *img = createImg(ctx);
    release(ctx);
    if (!img) return false;

    WithoutLayerActions actions(calls);
    calls.callObjects(layer, "setContents:", img);
    using SetDouble = void (*)(void *, void *, double);
    if (const auto setScale = reinterpret_cast<SetDouble>(calls.lookup(layer, "setContentsScale:"))) {
        setScale(layer, calls.selector("setContentsScale:"), snap.scale > 0.0 ? snap.scale : 1.0);
    }
    release(img);
    lastHostedGeneration[layer] = snap.generation;
    return true;
}

bool ComputeLayerWindowRectPx(GuestSceneCalls &calls, void *layer, hm::graphics::CGRect &outRectPx, double &outScale,
    bool *outInsideSheet = nullptr)
{
    if (!layer) return false;
    bool inSheet = false;
    void *root = layer;
    for (int depth = 0; depth < 64; ++depth) {
        if (!inSheet) {
            if (void *del = calls.callObject(root, "delegate")) {
                const char *dCls = calls.getClassName(calls.getObjectClass(del));
                if (dCls && std::strcmp(dCls, "_UIDropShadowClippingView") == 0) {
                    inSheet = true;
                }
            }
        }
        void *sup = calls.callObject(root, "superlayer");
        if (!sup || sup == root) break;
        root = sup;
    }
    if (outInsideSheet) *outInsideSheet = inSheet;
    using GetRect = hm::graphics::CGRect (*)(void *, void *);
    using ConvertRect = hm::graphics::CGRect (*)(void *, void *, hm::graphics::CGRect, void *);
    // Use presentationLayer when available so glass pills & frosted backdrops
    // move in lockstep with CoreAnimation slide/scale transitions (e.g. modal sheets).
    void *presLayer = calls.callObject(layer, "presentationLayer");
    void *srcLayer = presLayer ? presLayer : layer;
    void *presRoot = calls.callObject(root, "presentationLayer");
    void *dstRoot = (presLayer && presRoot) ? presRoot : root;
    const auto getBounds = reinterpret_cast<GetRect>(calls.lookup(srcLayer, "bounds"));
    const auto convRect = reinterpret_cast<ConvertRect>(calls.lookup(srcLayer, "convertRect:toLayer:"));
    if (!getBounds || !convRect) return false;
    const auto b = getBounds(srcLayer, calls.selector("bounds"));
    if (!std::isfinite(b.size.width) || !std::isfinite(b.size.height) || b.size.width <= 0.5 || b.size.height <= 0.5)
        return false;
    const auto winRect = convRect(srcLayer, calls.selector("convertRect:toLayer:"), b, dstRoot);
    double scaleX = hm_process_display_scale(CurrentSession().g_activeProcess);
    double scaleY = scaleX;
    uint32_t fbW = 0, fbH = 0;
    hm_ca_glass_get_target_size(&fbW, &fbH);
    const auto rootBounds = getBounds(dstRoot, calls.selector("bounds"));
    if (fbW >= 300 && fbH >= 300 &&
        std::isfinite(rootBounds.size.width) && std::isfinite(rootBounds.size.height) &&
        rootBounds.size.width > 100.0 && rootBounds.size.height > 100.0) {
        scaleX = static_cast<double>(fbW) / rootBounds.size.width;
        scaleY = static_cast<double>(fbH) / rootBounds.size.height;
    } else if (!std::isfinite(scaleX) || scaleX <= 1.01) {
        using GetDouble = double (*)(void *, void *);
        if (const auto getCS = reinterpret_cast<GetDouble>(calls.lookup(dstRoot, "contentsScale"))) {
            const double cs = getCS(dstRoot, calls.selector("contentsScale"));
            if (std::isfinite(cs) && cs > 1.0) {
                scaleX = cs;
                scaleY = cs;
            }
        }
    }
    if (!std::isfinite(scaleX) || scaleX <= 0.0) return false;
    outScale = 0.5 * (scaleX + scaleY);
    outRectPx = {
        {winRect.origin.x * scaleX, winRect.origin.y * scaleY},
        {winRect.size.width * scaleX, winRect.size.height * scaleY},
    };
    return std::isfinite(outRectPx.origin.x) && std::isfinite(outRectPx.origin.y) &&
           outRectPx.size.width > 1.0 && outRectPx.size.height > 1.0;
}

bool InstallGpuGlassSentinel(GuestSceneCalls &calls, void *layer, double radiusPts, uint32_t kind,
    float r, float g, float b, float a, bool darkMode, uint32_t flags = 0)
{
    hm::graphics::CGRect rectPx {};
    double scale = 1.0;
    bool insideSheet = false;
    if (!ComputeLayerWindowRectPx(calls, layer, rectPx, scale, &insideSheet)) return false;
    if (insideSheet) flags |= 16u;

    uint8_t existingId = 0;
    if (void *hd = GetAssociatedObj(layer, &kGlassIdKey)) {
        ReadNSDataBytes(calls, hd, &existingId, sizeof(existingId));
    }
    HmGlassDescriptor desc {};
    desc.x = static_cast<float>(rectPx.origin.x);
    desc.y = static_cast<float>(rectPx.origin.y);
    desc.width = static_cast<float>(rectPx.size.width);
    desc.height = static_cast<float>(rectPx.size.height);
    desc.corner_radius = static_cast<float>(std::max(0.0, radiusPts) * scale);
    // On GPUs without native Apple Liquid Glass (FramebufferFetch), use plain
    // Frosted Glass (kind = 0) without synthetic refraction/dispersion/sheen.
    (void)kind;
    desc.kind = 0u;
    desc.dark_mode = darkMode ? 1u : 0u;
    desc.flags = flags;
    desc.tint_r = r;
    desc.tint_g = g;
    desc.tint_b = b;
    desc.tint_a = a;
    const uint8_t id = hm_ca_glass_alloc_or_update(existingId, &desc);
    if (id == 0) return false;

    void *sentinel = GetGlassSentinelImage(id);
    if (!sentinel) return false;

    if (id != existingId) {
        if (void *hd = MakeNSDataCopy(calls, &id, sizeof(id)))
            SetAssociatedObj(layer, &kGlassIdKey, hd, 1);
        const char *lCls = calls.getClassName(calls.getObjectClass(layer));
        void *del = calls.callObject(layer, "delegate");
        const char *dCls = del ? calls.getClassName(calls.getObjectClass(del)) : "(nil)";
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
            "Glass alloc id=%{public}u layer=%{public}s del=%{public}s rect=(%{public}.0f,%{public}.0f %{public}.0fx%{public}.0f) r=%{public}.1f",
            id, lCls ? lCls : "?", dCls ? dCls : "(nil)",
            desc.x, desc.y, desc.width, desc.height, desc.corner_radius);
    }
    if (calls.callObject(layer, "contents") != sentinel) {
        WithoutLayerActions actions(calls);
        calls.callObjects(layer, "setContents:", sentinel);
        calls.callObjects(layer, "setBackgroundColor:", nullptr);
        using SetDouble = void (*)(void *, void *, double);
        if (const auto setBW = reinterpret_cast<SetDouble>(calls.lookup(layer, "setBorderWidth:")))
            setBW(layer, calls.selector("setBorderWidth:"), 0.0);
        RememberPreparedGuestImage(calls, layer, sentinel);
    }
    return true;
}

void StyleLayerAsGlassPill(GuestSceneCalls &calls, void *pill, const hm::graphics::CGRect &frame,
    double radius, float r, float g, float b, float a, bool darkMode, float tintStrength, bool isPressed = false)
{
    using SetRect = void (*)(void *, void *, hm::graphics::CGRect);
    using SetDouble = void (*)(void *, void *, double);
    using SetFloat = void (*)(void *, void *, float);
    const auto setFrame = reinterpret_cast<SetRect>(calls.lookup(pill, "setFrame:"));
    const auto setRadius = reinterpret_cast<SetDouble>(calls.lookup(pill, "setCornerRadius:"));
    const auto setBorderW = reinterpret_cast<SetDouble>(calls.lookup(pill, "setBorderWidth:"));
    const auto setOpacity = reinterpret_cast<SetFloat>(calls.lookup(pill, "setOpacity:"));
    if (setFrame) setFrame(pill, calls.selector("setFrame:"), frame);
    if (setRadius) setRadius(pill, calls.selector("setCornerRadius:"), radius);
    if (setOpacity) setOpacity(pill, calls.selector("setOpacity:"), 1.0f);
    if (calls.lookup(pill, "setCornerCurve:")) {
        void *curve = calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
            const_cast<char *>("continuous"));
        if (curve) calls.callObjects(pill, "setCornerCurve:", curve);
    }
    // Use real GPU Vulkan Liquid Glass SDF shader (blur + rim refraction + specular highlight)
    // when the pill is attached to the window; fall back to flat tint only if unattached.
    // Compact dark circular icon pills (e.g. Calculator top-bar buttons) have no specular
    // rim lighting on native iOS 26 (flags=1); other SDF buttons use a luminous rim (flags=2),
    // boosted to flags=8 when pressed/interactive.
    const bool isFlatDarkIcon = darkMode && frame.size.width <= 58.0 && frame.size.height <= 58.0 &&
        std::fabs(frame.size.width - frame.size.height) <= 4.0 &&
        r < 0.28f && g < 0.28f && b < 0.28f;
    const uint32_t glassFlags = isFlatDarkIcon ? 1u : (isPressed ? 8u : 2u);
    if (InstallGpuGlassSentinel(calls, pill, radius, 1 /* Liquid Glass */, r, g, b, a, darkMode, glassFlags)) {
        return;
    }
    const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
    if (void *bg = CreateSRGBColor(r, g, b, a)) {
        calls.callObjects(pill, "setBackgroundColor:", bg);
        if (rel) rel(bg);
    }
    if (setBorderW) setBorderW(pill, calls.selector("setBorderWidth:"), 0.85);
    const float br = darkMode ? 1.0f : 0.0f;
    const float bgC = darkMode ? 1.0f : 0.0f;
    const float bb = darkMode ? 1.0f : 0.0f;
    const float ba = darkMode ? (tintStrength > 0.5f ? 0.22f : 0.16f)
                              : (tintStrength > 0.5f ? 0.06f : 0.11f);
    if (void *bc = CreateSRGBColor(br, bgC, bb, ba)) {
        calls.callObjects(pill, "setBorderColor:", bc);
        if (rel) rel(bc);
    }
}

static bool IsLayerDarkMode(GuestSceneCalls &calls, void *layer)
{
    void *cur = layer;
    for (int d = 0; cur && d < 16; ++d) {
        if (void *del = calls.callObject(cur, "delegate")) {
            if (calls.lookup(del, "traitCollection")) {
                if (void *tc = calls.callObject(del, "traitCollection")) {
                    if (calls.lookup(tc, "userInterfaceStyle")) {
                        const long style = static_cast<long>(calls.callCount(tc, "userInterfaceStyle"));
                        if (style == 1) return false;
                        if (style == 2) return true;
                    }
                }
            }
        }
        cur = calls.callObject(cur, "superlayer");
    }
    return CurrentSession().interfaceStyle.load(std::memory_order_relaxed) == 2;
}

void SyncGlassProxyForSDFLayer(GuestSceneCalls &calls, void *sdfHost)
{
    struct GlassPill {
        hm::graphics::CGRect frame {};
        double radius = 0.0;
        float r = 0, g = 0, b = 0, a = 1.0f;
        float maxTintA = 0.0f;
        bool isPressed = false;
    };
    struct TintGroup {
        GlassRGBA tint {};
        std::vector<hm::graphics::CGRect> rects;
    };

    const bool darkMode = IsLayerDarkMode(calls, sdfHost);
    const float baseR = darkMode ? 0.22f : 0.97f;
    const float baseG = darkMode ? 0.22f : 0.97f;
    const float baseB = darkMode ? 0.24f : 0.99f;
    const float baseA = darkMode ? 0.34f : 0.46f;

    std::vector<GlassPill> pills;
    std::vector<TintGroup> tintGroups;

    using GetRect = hm::graphics::CGRect (*)(void *, void *);
    using GetDouble = double (*)(void *, void *);

    // Collect visible CASDFElementLayer geometry in sdfHost's coordinate space.
    using ConvertRect = hm::graphics::CGRect (*)(void *, void *, hm::graphics::CGRect, void *);
    const auto getHostBounds = reinterpret_cast<GetRect>(calls.lookup(sdfHost, "bounds"));
    const hm::graphics::CGRect hostBounds = getHostBounds ? getHostBounds(sdfHost, calls.selector("bounds")) : hm::graphics::CGRect{};
    static const char kSdfRestSizeKey = 0;
    struct CollectedElem {
        hm::graphics::CGRect frame {};
        double radius = 0.0;
        bool isPressed = false;
    };
    const auto collectElements = [&](auto &self, void *node, std::vector<CollectedElem> &out) -> void {
        if (!node) return;
        const char *cls = calls.getClassName(calls.getObjectClass(node));
        if (cls && std::strcmp(cls, "CASDFElementLayer") == 0) {
            if (!calls.callCount(node, "isHidden")) {
                const auto getB = reinterpret_cast<GetRect>(calls.lookup(node, "bounds"));
                const auto conv = reinterpret_cast<ConvertRect>(calls.lookup(node, "convertRect:toLayer:"));
                const auto getF = reinterpret_cast<GetRect>(calls.lookup(node, "frame"));
                const auto getR = reinterpret_cast<GetDouble>(calls.lookup(node, "cornerRadius"));
                hm::graphics::CGRect f {};
                if (getB && conv) {
                    f = conv(node, calls.selector("convertRect:toLayer:"), getB(node, calls.selector("bounds")), sdfHost);
                    f.origin.x -= hostBounds.origin.x;
                    f.origin.y -= hostBounds.origin.y;
                } else if (getF) {
                    f = getF(node, calls.selector("frame"));
                }
                double rad = getR ? getR(node, calls.selector("cornerRadius")) : 0.0;
                if (std::isfinite(f.origin.x) && std::isfinite(f.origin.y) &&
                    f.size.width > 1.0 && f.size.height > 1.0) {
                    // Track rest size per CASDFElementLayer and clamp ONLY small isotropic
                    // button-press bounce (1.015x..1.35x on both axes). Never clamp genuine
                    // morph/layout transitions such as a circular Search button expanding
                    // into a full-width Search Bar capsule.
                    struct RestSize { double w; double h; };
                    RestSize rest {f.size.width, f.size.height};
                    bool isPressed = false;
                    if (void *rd = GetAssociatedObj(node, &kSdfRestSizeKey)) {
                        if (ReadNSDataBytes(calls, rd, &rest, sizeof(rest)) && rest.w > 1.0 && rest.h > 1.0) {
                            const double sw = f.size.width / rest.w;
                            const double sh = f.size.height / rest.h;
                            const bool isotropicPress = (sw > 1.015 || sh > 1.015) &&
                                sw <= 1.35 && sh <= 1.35 && std::fabs(sw - sh) <= 0.22;
                            if (isotropicPress) {
                                isPressed = true;
                                const double maxScale = 1.06;
                                const double cx = f.origin.x + f.size.width * 0.5;
                                const double cy = f.origin.y + f.size.height * 0.5;
                                if (sw > maxScale) f.size.width = rest.w * maxScale;
                                if (sh > maxScale) f.size.height = rest.h * maxScale;
                                f.origin.x = cx - f.size.width * 0.5;
                                f.origin.y = cy - f.size.height * 0.5;
                            } else if (sw > 1.35 || sh > 1.35 || sw < 0.72 || sh < 0.72 || std::fabs(sw - sh) > 0.22) {
                                // Accept genuine morph/layout/orientation resize (e.g. circle -> search bar).
                                rest = {f.size.width, f.size.height};
                                if (void *nd = MakeNSDataCopy(calls, &rest, sizeof(rest)))
                                    SetAssociatedObj(node, &kSdfRestSizeKey, nd, 1);
                            }
                        }
                    } else {
                        if (void *nd = MakeNSDataCopy(calls, &rest, sizeof(rest)))
                            SetAssociatedObj(node, &kSdfRestSizeKey, nd, 1);
                    }
                    // Keep circular pills perfectly circular only when the pill is actually square.
                    if (rad > 0.0 && std::fabs(f.size.width - f.size.height) <= 2.0 && rad >= f.size.width * 0.45) {
                        rad = std::min(f.size.width, f.size.height) * 0.5;
                    }
                    out.push_back(CollectedElem{f, rad, isPressed});
                }
            }
            return;
        }
        void *subs = calls.callObject(node, "sublayers");
        const unsigned long n = subs ? calls.callCount(subs, "count") : 0;
        for (unsigned long i = 0; i < n; ++i)
            self(self, calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), out);
    };

    // Walk the SwiftUI.SDFLayer / UIKit glass container tree to extract base glass
    // pills + tint groups, saving kind & tint metadata before neutralizing
    // CASDFLayer/CABackdropLayer. Capture hostHidden before walkSdf in case
    // sdfHost itself is a CABackdropLayer (e.g. UIKit.UISDFBackdropView).
    const char *sdfHostCls = calls.getClassName(calls.getObjectClass(sdfHost));
    const bool uiKitGlassHost = !sdfHostCls || std::strcmp(sdfHostCls, "SwiftUI.SDFLayer") != 0;
    const bool hostHidden = calls.callCount(sdfHost, "isHidden") != 0;
    void *existingProxy = GetAssociatedObj(sdfHost, &kGlassProxyContainerKey);
    const auto walkSdf = [&](auto &self, void *node, bool underGlassBackdrop) -> void {
        if (!node || node == existingProxy) return;
        const char *cls = calls.getClassName(calls.getObjectClass(node));
        if (!cls) return;

        if (std::strcmp(cls, "CABackdropLayer") == 0) {
            void *flts = calls.callObject(node, "filters");
            GuestColorMatrix mat {};
            bool isGlassBg = false, isVib = false;
            ExtractColorMatrixFromFilters(calls, flts, mat, isGlassBg, isVib);
            const bool glassBd = underGlassBackdrop || isGlassBg || calls.callCount(node, "isHidden") != 0 || (node == sdfHost);
            // Walk children first to capture base CASDFLayer before hiding.
            void *subs = calls.callObject(node, "sublayers");
            const unsigned long n = subs ? calls.callCount(subs, "count") : 0;
            for (unsigned long i = 0; i < n; ++i)
                self(self, calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), glassBd);
            // Neutralize CABackdropLayer so CARenderer never runs glassBackground shader.
            if (calls.lookup(node, "setEnabled:"))
                calls.callObjects(node, "setEnabled:", nullptr);
            if (calls.callObject(node, "filters")) calls.callObjects(node, "setFilters:", nullptr);
            if (calls.callObject(node, "backgroundFilters")) calls.callObjects(node, "setBackgroundFilters:", nullptr);
            if (calls.callObject(node, "compositingFilter")) calls.callObjects(node, "setCompositingFilter:", nullptr);
            if (node == sdfHost) {
                if (calls.callObject(node, "contents")) calls.callObjects(node, "setContents:", nullptr);
                if (calls.callObject(node, "backgroundColor")) calls.callObjects(node, "setBackgroundColor:", nullptr);
            } else if (!calls.callCount(node, "isHidden")) {
                calls.callObjects(node, "setHidden:", reinterpret_cast<void *>(1));
            }
            return;
        }

        if (std::strcmp(cls, "CASDFLayer") == 0) {
            uint8_t kind = 0;
            if (void *kd = GetAssociatedObj(node, &kSavedSdfKindKey)) {
                ReadNSDataBytes(calls, kd, &kind, sizeof(kind));
            }
            GlassRGBA savedTint {};
            bool hasSavedTint = false;
            if (void *td = GetAssociatedObj(node, &kSavedSdfTintKey)) {
                hasSavedTint = ReadNSDataBytes(calls, td, &savedTint, sizeof(savedTint));
            }

            void *eff = calls.lookup(node, "effect") ? calls.callObject(node, "effect") : nullptr;
            const char *effCls = eff ? calls.getClassName(calls.getObjectClass(eff)) : nullptr;
            void *comp = calls.callObject(node, "compositingFilter");
            bool isDestIn = false;
            if (comp) {
                void *d = calls.callObject(comp, "description");
                const char *s = d ? reinterpret_cast<const char *>(calls.callObject(d, "UTF8String")) : nullptr;
                if (s && std::strstr(s, "destIn")) isDestIn = true;
            }
            GuestColorMatrix mat {};
            bool isGlassBg = false, isVib = false;
            // Only query presentationLayer.filters while an animation is actively
            // attached; once animationKeys empties, always read the model layer's
            // filters so hidden CASDFLayers never stay stuck on a stale mid-animation
            // presentationLayer color (e.g. Calculator operator orange<->white toggle).
            void *nodeAnimKeys = calls.callObject(node, "animationKeys");
            const bool nodeAnimating = nodeAnimKeys && calls.callCount(nodeAnimKeys, "count") > 0;
            if (nodeAnimating && CurrentSession().frameSchedule) {
                hm_frame_schedule_arm_settle(CurrentSession().frameSchedule);
            }
            void *pNode = nodeAnimating ? calls.callObject(node, "presentationLayer") : nullptr;
            void *nodeFlts = pNode ? calls.callObject(pNode, "filters") : nullptr;
            if (!nodeFlts) nodeFlts = calls.callObject(node, "filters");
            const bool hasMat = ExtractColorMatrixFromFilters(calls, nodeFlts, mat, isGlassBg, isVib);

            if (kind == 0) {
                if (isDestIn && !uiKitGlassHost) {
                    kind = 3;
                } else if (underGlassBackdrop || (effCls && std::strcmp(effCls, "CASDFOutputEffect") == 0)) {
                    kind = 1;
                } else if (hasMat || (effCls && std::strcmp(effCls, "CASDFGradientEffect") == 0)) {
                    kind = 2;
                } else {
                    kind = 3;
                }
                if (void *kd = MakeNSDataCopy(calls, &kind, sizeof(kind)))
                    SetAssociatedObj(node, &kSavedSdfKindKey, kd, 1);
            }
            if (kind == 2) {
                if (hasMat) {
                    const float *m = mat.m;
                    const float bg = darkMode ? 0.08f : 0.96f;
                    savedTint.r = std::clamp(m[0] * bg + m[1] * bg + m[2] * bg + m[3] + m[4], 0.0f, 1.0f);
                    savedTint.g = std::clamp(m[5] * bg + m[6] * bg + m[7] * bg + m[8] + m[9], 0.0f, 1.0f);
                    savedTint.b = std::clamp(m[10] * bg + m[11] * bg + m[12] * bg + m[13] + m[14], 0.0f, 1.0f);
                    savedTint.a = std::clamp(m[18] + m[19], 0.0f, 1.0f);
                    hasSavedTint = true;
                    if (void *td = MakeNSDataCopy(calls, &savedTint, sizeof(savedTint)))
                        SetAssociatedObj(node, &kSavedSdfTintKey, td, 1);
                } else {
                    // Since we no longer strip filters on CASDFLayer, missing filters means
                    // SwiftUI removed the tint (e.g. selected operator button -> pure white).
                    hasSavedTint = false;
                    SetAssociatedObj(node, &kSavedSdfTintKey, nullptr, 1);
                }
            }

            if (kind == 1) {
                std::vector<CollectedElem> elems;
                collectElements(collectElements, node, elems);
                for (const auto &el : elems) {
                    pills.push_back(GlassPill{el.frame, el.radius, baseR, baseG, baseB, baseA, 0.0f, el.isPressed});
                }
            } else if (kind == 2 && hasSavedTint && savedTint.a > 0.005f) {
                std::vector<CollectedElem> elems;
                collectElements(collectElements, node, elems);
                if (!elems.empty()) {
                    TintGroup tg;
                    tg.tint = savedTint;
                    for (const auto &el : elems) tg.rects.push_back(el.frame);
                    tintGroups.push_back(std::move(tg));
                }
            }

            // Neutralize CASDFLayer by hiding it so CARenderer never invokes unsupported
            // SDF shaders, while preserving `filters` so SwiftUI's in-place colorMatrix
            // animations (e.g. operator button orange<->white transitions) run to completion.
            if (eff && calls.lookup(node, "setEffect:"))
                calls.callObjects(node, "setEffect:", nullptr);
            if (calls.callObject(node, "backgroundFilters")) calls.callObjects(node, "setBackgroundFilters:", nullptr);
            if (comp) calls.callObjects(node, "setCompositingFilter:", nullptr);
            if (!calls.callCount(node, "isHidden")) calls.callObjects(node, "setHidden:", reinterpret_cast<void *>(1));
            // Also neutralize any nested SDFPortalLayer (CAPortalLayer) children so
            // hidesSourceLayer=YES does not hide the foreground button labels!
            void *sdfSubs = calls.callObject(node, "sublayers");
            const unsigned long sdfN = sdfSubs ? calls.callCount(sdfSubs, "count") : 0;
            for (unsigned long si = 0; si < sdfN; ++si)
                self(self, calls.callObjects(sdfSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(si)), underGlassBackdrop);
            return;
        }

        // Neutralize SwiftUI SDFPortalLayer (CAPortalLayer): interactive glass
        // attaches a portal with hidesSourceLayer=YES pointing at the foreground
        // label container. Since CASDFLayer is neutralized, leaving hidesSourceLayer
        // enabled hides all foreground labels in CARenderer!
        if (std::strstr(cls, "PortalLayer") != nullptr || calls.lookup(node, "setHidesSourceLayer:")) {
            if (void *src = calls.lookup(node, "sourceLayer") ? calls.callObject(node, "sourceLayer") : nullptr) {
                using GetFlt = float (*)(void *, void *);
                using SetFlt = void (*)(void *, void *, float);
                const auto getOp = reinterpret_cast<GetFlt>(calls.lookup(src, "opacity"));
                const auto setOp = reinterpret_cast<SetFlt>(calls.lookup(src, "setOpacity:"));
                if (getOp && setOp && getOp(src, calls.selector("opacity")) < 0.05f) {
                    WithoutLayerActions opAct(calls);
                    setOp(src, calls.selector("setOpacity:"), 1.0f);
                }
            }
            if (calls.lookup(node, "setHidesSourceLayer:"))
                calls.callObjects(node, "setHidesSourceLayer:", nullptr);
            if (calls.lookup(node, "setSourceLayer:"))
                calls.callObjects(node, "setSourceLayer:", nullptr);
            if (!calls.callCount(node, "isHidden"))
                calls.callObjects(node, "setHidden:", reinterpret_cast<void *>(1));
            return;
        }

        void *subs = calls.callObject(node, "sublayers");
        const unsigned long n = subs ? calls.callCount(subs, "count") : 0;
        for (unsigned long i = 0; i < n; ++i)
            self(self, calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), underGlassBackdrop);
    };
    walkSdf(walkSdf, sdfHost, uiKitGlassHost);

    // iOS 27 UIKit._GlassGroupView single-pill hosts (e.g. SBDockView 343x93 r=34,
    // SBXCloseBoxView 26x26 r=13, editing pill buttons 64x26 r=13) carry their own
    // pill bounds + cornerRadius while their nested CASDFElementLayer has 0x0 bounds
    // (or no CASDFElementLayer at all). When walkSdf found no sized SDF elements,
    // synthesize one exact pill from sdfHost's own rounded bounds — never for
    // unrounded (r == 0) full-width group containers like 364x139 search containers.
    if (uiKitGlassHost && pills.empty() && !hostHidden) {
        const auto getHostR = reinterpret_cast<GetDouble>(calls.lookup(sdfHost, "cornerRadius"));
        double hostRadius = getHostR ? getHostR(sdfHost, calls.selector("cornerRadius")) : 0.0;
        if (hostRadius <= 0.5) {
            void *anc = calls.callObject(sdfHost, "superlayer");
            for (int depth = 0; anc && depth < 3 && hostRadius <= 0.5; ++depth) {
                if (const auto getSupR = reinterpret_cast<GetDouble>(calls.lookup(anc, "cornerRadius")))
                    hostRadius = getSupR(anc, calls.selector("cornerRadius"));
                anc = calls.callObject(anc, "superlayer");
            }
        }
        if (hostRadius <= 0.5 &&
            hostBounds.size.width >= 20.0 && hostBounds.size.width <= 140.0 &&
            hostBounds.size.height >= 18.0 && hostBounds.size.height <= 48.0) {
            // Compact capsule glass controls (e.g. SBHEditButton / SBHEditingDoneButton 64x26)
            // whose cornerRadius is applied via CASDF capsule geometry rather than CALayer.cornerRadius.
            hostRadius = hostBounds.size.height * 0.5;
        }
        const bool isFullWidthContainer = hostBounds.size.width > 355.0 && hostBounds.size.height > 60.0;
        if (hostRadius > 0.5 && !isFullWidthContainer &&
            std::isfinite(hostBounds.size.width) && std::isfinite(hostBounds.size.height) &&
            hostBounds.size.width > 8.0 && hostBounds.size.height > 8.0) {
            const hm::graphics::CGRect pillRect {{0.0, 0.0}, hostBounds.size};
            pills.push_back(GlassPill{pillRect, hostRadius, baseR, baseG, baseB, baseA, 0.0f, false});
        }
    }

    // Composite tint groups onto matching base glass pills.
    for (const auto &tg : tintGroups) {
        for (const auto &tr : tg.rects) {
            for (auto &pill : pills) {
                if (std::abs(pill.frame.origin.x - tr.origin.x) < 1.5 &&
                    std::abs(pill.frame.origin.y - tr.origin.y) < 1.5 &&
                    std::abs(pill.frame.size.width - tr.size.width) < 1.5 &&
                    std::abs(pill.frame.size.height - tr.size.height) < 1.5) {
                    const float ta = tg.tint.a;
                    pill.r = pill.r * (1.0f - ta) + tg.tint.r * ta;
                    pill.g = pill.g * (1.0f - ta) + tg.tint.g * ta;
                    pill.b = pill.b * (1.0f - ta) + tg.tint.b * ta;
                    pill.a = std::max(pill.a, std::clamp(baseA + ta * (0.86f - baseA), baseA, 0.88f));
                    pill.maxTintA = std::max(pill.maxTintA, ta);
                }
            }
        }
    }

    // Fingerprint steady-state geometry + tint + theme to make frames 2..N zero-cost.
    uint64_t fp = darkMode ? 0xcbf29ce484222325ULL : 0x100000001b3ULL;
    auto mix = [&](uint64_t v) { fp ^= v; fp *= 0x100000001b3ULL; };
    mix(pills.size());
    for (const auto &p : pills) {
        mix(static_cast<uint64_t>(std::lround(p.frame.origin.x * 4.0)));
        mix(static_cast<uint64_t>(std::lround(p.frame.origin.y * 4.0)));
        mix(static_cast<uint64_t>(std::lround(p.frame.size.width * 4.0)));
        mix(static_cast<uint64_t>(std::lround(p.frame.size.height * 4.0)));
        mix(static_cast<uint64_t>(std::lround(p.radius * 4.0)));
        mix(static_cast<uint64_t>(std::lround(p.r * 255.0f)) |
            (static_cast<uint64_t>(std::lround(p.g * 255.0f)) << 8) |
            (static_cast<uint64_t>(std::lround(p.b * 255.0f)) << 16) |
            (static_cast<uint64_t>(std::lround(p.a * 255.0f)) << 24) |
            (p.isPressed ? (1ULL << 32) : 0ULL));
    }

    void *sdfParent = calls.callObject(sdfHost, "superlayer");
    if (!sdfParent) return;
    const auto getHostFrame = reinterpret_cast<GetRect>(calls.lookup(sdfHost, "frame"));
    const hm::graphics::CGRect hostFrame = getHostFrame ? getHostFrame(sdfHost, calls.selector("frame")) : hm::graphics::CGRect{};

    auto ensureProxyBehind = [&]() -> bool {
        if (!existingProxy || !sdfParent) return false;
        using SetRect = void (*)(void *, void *, hm::graphics::CGRect);
        const auto getPF = reinterpret_cast<GetRect>(calls.lookup(existingProxy, "frame"));
        const auto curPF = getPF ? getPF(existingProxy, calls.selector("frame")) : hm::graphics::CGRect{};
        const bool frameDiff = std::abs(curPF.origin.x - hostFrame.origin.x) > 0.25 ||
            std::abs(curPF.origin.y - hostFrame.origin.y) > 0.25 ||
            std::abs(curPF.size.width - hostFrame.size.width) > 0.25 ||
            std::abs(curPF.size.height - hostFrame.size.height) > 0.25;
        const bool curHidden = calls.callCount(existingProxy, "isHidden") != 0;
        const bool wantHidden = hostHidden || pills.empty();
        bool needReorder = (calls.callObject(existingProxy, "superlayer") != sdfParent);
        if (!needReorder) {
            void *pSubs = calls.callObject(sdfParent, "sublayers");
            const unsigned long pCnt = pSubs ? calls.callCount(pSubs, "count") : 0;
            void *firstSub = (pCnt > 0)
                ? calls.callObjects(pSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(0)) : nullptr;
            if (firstSub != existingProxy) needReorder = true;
        }
        bool needGpReorder = false;
        void *reorderParent = nullptr;
        void *reorderChild = nullptr;
        {
            void *anc = sdfParent;
            for (int up = 0; up < 3 && anc; ++up) {
                void *sup = calls.callObject(anc, "superlayer");
                if (!sup) break;
                void *supSubs = calls.callObject(sup, "sublayers");
                const unsigned long supCnt = supSubs ? calls.callCount(supSubs, "count") : 0;
                if (supCnt >= 2) {
                    void *firstSupSub = calls.callObjects(supSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(0));
                    if (firstSupSub && firstSupSub != anc) {
                        void *fd = calls.callObject(firstSupSub, "delegate");
                        const char *fdCls = fd ? calls.getClassName(calls.getObjectClass(fd)) : nullptr;
                        void *ancDel = calls.callObject(anc, "delegate");
                        const char *ancCls = ancDel ? calls.getClassName(calls.getObjectClass(ancDel)) : nullptr;
                        const bool ancIsGlassBg = (anc == sdfParent) || (ancCls && (
                            std::strstr(ancCls, "Glass") != nullptr ||
                            std::strstr(ancCls, "Backdrop") != nullptr ||
                            std::strstr(ancCls, "Background") != nullptr ||
                            std::strstr(ancCls, "Platter") != nullptr ||
                            std::strstr(ancCls, "SDF") != nullptr ||
                            std::strstr(ancCls, "Effect") != nullptr));
                        const bool firstIsContent = fdCls && (
                            std::strstr(fdCls, "GlassInteraction") != nullptr ||
                            std::strstr(fdCls, "ButtonBar") != nullptr ||
                            std::strstr(fdCls, "NavigationBarPlatter") != nullptr ||
                            std::strstr(fdCls, "HostedViewContainer") != nullptr ||
                            std::strstr(fdCls, "_UIInheritedView") != nullptr ||
                            std::strstr(fdCls, "UIButton") != nullptr ||
                            std::strstr(fdCls, "UIImageView") != nullptr ||
                            std::strstr(fdCls, "UILabel") != nullptr ||
                            std::strstr(fdCls, "BarItem") != nullptr ||
                            std::strstr(fdCls, "Search") != nullptr ||
                            std::strstr(fdCls, "ContentView") != nullptr);
                        if (ancIsGlassBg || firstIsContent) {
                            needGpReorder = true;
                            reorderParent = sup;
                            reorderChild = anc;
                            break;
                        }
                    }
                }
                anc = sup;
            }
        }
        if (!frameDiff && curHidden == wantHidden && !needReorder && !needGpReorder) return false;
        WithoutLayerActions act(calls);
        if (frameDiff) {
            if (const auto setF = reinterpret_cast<SetRect>(calls.lookup(existingProxy, "setFrame:")))
                setF(existingProxy, calls.selector("setFrame:"), hostFrame);
        }
        if (curHidden != wantHidden) {
            calls.callObjects(existingProxy, "setHidden:", reinterpret_cast<void *>(wantHidden ? 1 : 0));
        }
        if (needReorder) {
            using InsertIdx = void (*)(void *, void *, void *, unsigned);
            if (const auto ins = reinterpret_cast<InsertIdx>(calls.lookup(sdfParent, "insertSublayer:atIndex:"))) {
                ins(sdfParent, calls.selector("insertSublayer:atIndex:"), existingProxy, 0);
            } else if (calls.lookup(sdfParent, "insertSublayer:below:")) {
                calls.callObjects(sdfParent, "insertSublayer:below:", existingProxy, sdfHost);
            }
        }
        if (needGpReorder && reorderParent && reorderChild) {
            using InsertIdx = void (*)(void *, void *, void *, unsigned);
            using SetDbl = void (*)(void *, void *, double);
            if (const auto setZ = reinterpret_cast<SetDbl>(calls.lookup(reorderChild, "setZPosition:")))
                setZ(reorderChild, calls.selector("setZPosition:"), -1.0);
            if (const auto ins = reinterpret_cast<InsertIdx>(calls.lookup(reorderParent, "insertSublayer:atIndex:")))
                ins(reorderParent, calls.selector("insertSublayer:atIndex:"), reorderChild, 0);
        }
        return true;
    };

    uint64_t prevFp = 0;
    if (void *hd = GetAssociatedObj(sdfHost, &kGlassProxyHashKey)) {
        if (ReadNSDataBytes(calls, hd, &prevFp, sizeof(prevFp)) && prevFp == fp && existingProxy) {
            ensureProxyBehind();
            // Refresh live screen-space glass rects for scrolling / animations.
            if (void *curSubs = calls.callObject(existingProxy, "sublayers")) {
                const unsigned long curCount = calls.callCount(curSubs, "count");
                for (size_t i = 0; i < pills.size() && i < curCount; ++i) {
                    void *pillLayer = calls.callObjects(curSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (!pillLayer) continue;
                    const auto &p = pills[i];
                    const bool isFlatDarkIcon = darkMode && p.frame.size.width <= 58.0 && p.frame.size.height <= 58.0 &&
                        std::fabs(p.frame.size.width - p.frame.size.height) <= 4.0 &&
                        p.r < 0.28f && p.g < 0.28f && p.b < 0.28f;
                    const uint32_t glassFlags = isFlatDarkIcon ? 1u : (p.isPressed ? 8u : 2u);
                    InstallGpuGlassSentinel(calls, pillLayer, p.radius, 1 /* Liquid Glass */, p.r, p.g, p.b, p.a, darkMode, glassFlags);
                }
            }
            return;
        }
    }

    WithoutLayerActions actions(calls);
    if (pills.empty()) {
        if (existingProxy) {
            calls.callObjects(existingProxy, "setHidden:", reinterpret_cast<void *>(1));
        }
        if (void *hd = MakeNSDataCopy(calls, &fp, sizeof(fp)))
            SetAssociatedObj(sdfHost, &kGlassProxyHashKey, hd, 1);
        return;
    }

    void *caLayerCls = calls.getClass("CALayer");
    if (!existingProxy) {
        existingProxy = calls.callObject(caLayerCls, "layer");
        if (!existingProxy) return;
        using SetRect = void (*)(void *, void *, hm::graphics::CGRect);
        if (const auto setF = reinterpret_cast<SetRect>(calls.lookup(existingProxy, "setFrame:")))
            setF(existingProxy, calls.selector("setFrame:"), hostFrame);
        using InsertIdx = void (*)(void *, void *, void *, unsigned);
        if (const auto ins = reinterpret_cast<InsertIdx>(calls.lookup(sdfParent, "insertSublayer:atIndex:"))) {
            ins(sdfParent, calls.selector("insertSublayer:atIndex:"), existingProxy, 0);
        } else if (calls.lookup(sdfParent, "insertSublayer:below:")) {
            calls.callObjects(sdfParent, "insertSublayer:below:", existingProxy, sdfHost);
        }
        SetAssociatedObj(sdfHost, &kGlassProxyContainerKey, existingProxy, 1);
        ensureProxyBehind();
    } else if (calls.callCount(existingProxy, "isHidden") && !hostHidden) {
        calls.callObjects(existingProxy, "setHidden:", nullptr);
    }

    void *curSubs = calls.callObject(existingProxy, "sublayers");
    unsigned long curCount = curSubs ? calls.callCount(curSubs, "count") : 0;
    while (curCount > pills.size()) {
        void *last = calls.callObjects(curSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(curCount - 1));
        if (last) calls.callObject(last, "removeFromSuperlayer");
        --curCount;
    }
    while (curCount < pills.size()) {
        if (void *p = calls.callObject(caLayerCls, "layer"))
            calls.callObjects(existingProxy, "addSublayer:", p);
        ++curCount;
    }
    curSubs = calls.callObject(existingProxy, "sublayers");
    curCount = curSubs ? calls.callCount(curSubs, "count") : 0;
    for (size_t i = 0; i < pills.size() && i < curCount; ++i) {
        void *pillLayer = calls.callObjects(curSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
        if (!pillLayer) continue;
        const auto &p = pills[i];
        StyleLayerAsGlassPill(calls, pillLayer, p.frame, p.radius, p.r, p.g, p.b, p.a, darkMode, p.maxTintA, p.isPressed);
    }
    if (void *hd = MakeNSDataCopy(calls, &fp, sizeof(fp)))
        SetAssociatedObj(sdfHost, &kGlassProxyHashKey, hd, 1);
    ensureProxyBehind();
}

void PrepareCompatibleLayer(GuestSceneCalls &calls, void *layer, const char *layerClass, const char *delegateClass)
{
    if (!layer) return;

    // On iOS 27, a collapsed bottom circular Search button (InlineSearchBarViewRepresentation)
    // sizes UISearchBarTextField to 44x28 and leaves UISearchBarTextFieldLabel ("Search")
    // at x=40.5, w=3.5 sticking out past the right edge of the circular frosted glass pill.
    // Hide the placeholder/canvas sublayers while collapsed (width <= 58pt) and reveal them
    // automatically once expanded into a full-width search bar.
    if (delegateClass && (std::strcmp(delegateClass, "UISearchBarTextFieldLabel") == 0 ||
            std::strcmp(delegateClass, "_UISearchTextFieldCanvasView") == 0)) {
        void *sup = calls.callObject(layer, "superlayer");
        if (sup) {
            using GetRect = hm::graphics::CGRect (*)(void *, void *);
            const auto getF = reinterpret_cast<GetRect>(calls.lookup(sup, "frame"));
            const auto sf = getF ? getF(sup, calls.selector("frame")) : hm::graphics::CGRect{};
            if (sf.size.width > 1.0 && sf.size.width <= 58.0) {
                if (!calls.callCount(layer, "isHidden")) {
                    WithoutLayerActions actions(calls);
                    calls.callObjects(layer, "setHidden:", reinterpret_cast<void *>(1));
                }
                return;
            } else if (sf.size.width > 58.0 && calls.callCount(layer, "isHidden")) {
                WithoutLayerActions actions(calls);
                calls.callObjects(layer, "setHidden:", nullptr);
            }
        }
    }
    if (delegateClass && std::strcmp(delegateClass, "UISearchBarTextField") == 0) {
        using GetRect = hm::graphics::CGRect (*)(void *, void *);
        const auto getF = reinterpret_cast<GetRect>(calls.lookup(layer, "frame"));
        const auto f = getF ? getF(layer, calls.selector("frame")) : hm::graphics::CGRect{};
        if (f.size.width > 1.0 && f.size.width <= 58.0 && !calls.callCount(layer, "masksToBounds")) {
            WithoutLayerActions actions(calls);
            calls.callObjects(layer, "setMasksToBounds:", reinterpret_cast<void *>(1));
        }
    }

    // 1b. iOS 26 NavigationStack toolbar transitions (e.g. "Continue", "Save", "<")
    //     wrap NavigationBarPlatterRepresentable inside a SwiftUI._UIInheritedView
    //     that starts at opacity=0, scale=0.2, gaussianBlur and relies on AnimationKit
    //     to drive it to opacity=1 / identity. When no sibling platter is visible and
    //     no CAAnimation is attached, un-stick the wrapper so the button label renders.
    if (delegateClass && std::strstr(delegateClass, "UIPlatformGlassInteractionView") != nullptr &&
            !calls.callCount(layer, "isHidden")) {
        using GetRect = hm::graphics::CGRect (*)(void *, void *);
        using SetRect = void (*)(void *, void *, hm::graphics::CGRect);
        using GetFlt = float (*)(void *, void *);
        using SetFlt = void (*)(void *, void *, float);
        struct CATransform3DLocal { double m[16]; };
        using SetTransform3D = void (*)(void *, void *, CATransform3DLocal);
        const auto getOp = reinterpret_cast<GetFlt>(calls.lookup(layer, "opacity"));
        void *d1Subs = calls.callObject(layer, "sublayers");
        const unsigned long d1Count = d1Subs ? calls.callCount(d1Subs, "count") : 0;
        bool hasVisiblePlatter = false;
        void *stuckWrapper = nullptr;
        void *stuckParent = nullptr;
        // Walk down to find whether a d=1 subtree actually has a visible CGDrawingLayer/UILabel
        // (effective opacity >= 0.35 across all intermediate wrappers).
        auto subtreeEffectiveOpacity = [&](auto &self, void *n, float acc, int depth) -> float {
            if (!n || depth > 10 || calls.callCount(n, "isHidden")) return 0.0f;
            const float op = getOp ? getOp(n, calls.selector("opacity")) : 1.0f;
            acc *= op;
            if (acc < 0.02f) return 0.0f;
            const char *lc = calls.getClassName(calls.getObjectClass(n));
            if (lc && (std::strstr(lc, "CGDrawingLayer") != nullptr ||
                    std::strstr(lc, "UILabelLayer") != nullptr)) {
                return calls.callObject(n, "contents") ? acc : 0.0f;
            }
            if (calls.callObject(n, "contents")) return acc;
            void *subs = calls.callObject(n, "sublayers");
            const unsigned long cnt = subs ? calls.callCount(subs, "count") : 0;
            float best = 0.0f;
            for (unsigned long i = 0; i < cnt && i < 8; ++i) {
                const float r = self(self, calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), acc, depth + 1);
                if (r > best) best = r;
            }
            return best;
        };
        for (unsigned long i = 0; i < d1Count; ++i) {
            void *d1 = calls.callObjects(d1Subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
            if (!d1 || calls.callCount(d1, "isHidden")) continue;
            if (subtreeEffectiveOpacity(subtreeEffectiveOpacity, d1, 1.0f, 0) >= 0.35f) {
                hasVisiblePlatter = true;
            }
            const float d1Op = getOp ? getOp(d1, calls.selector("opacity")) : 1.0f;
            if (d1Op < 0.05f) continue;
            void *d2Subs = calls.callObject(d1, "sublayers");
            const unsigned long d2Count = d2Subs ? calls.callCount(d2Subs, "count") : 0;
            for (unsigned long j = 0; j < d2Count; ++j) {
                void *d2 = calls.callObjects(d2Subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(j));
                if (!d2 || calls.callCount(d2, "isHidden")) continue;
                void *d2Del = calls.callObject(d2, "delegate");
                const char *d2Cls = d2Del ? calls.getClassName(calls.getObjectClass(d2Del)) : nullptr;
                const float d2Op = getOp ? getOp(d2, calls.selector("opacity")) : 1.0f;
                if (d2Cls && std::strcmp(d2Cls, "SwiftUI._UIInheritedView") == 0 && d2Op < 0.05f) {
                    void *ak = calls.callObject(d2, "animationKeys");
                    const unsigned long akc = ak ? calls.callCount(ak, "count") : 0;
                    if (akc == 0) {
                        void *d3Subs = calls.callObject(d2, "sublayers");
                        const unsigned long d3Count = d3Subs ? calls.callCount(d3Subs, "count") : 0;
                        for (unsigned long k = 0; k < d3Count && k < 4; ++k) {
                            void *d3 = calls.callObjects(d3Subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(k));
                            void *d3Del = d3 ? calls.callObject(d3, "delegate") : nullptr;
                            const char *d3Cls = d3Del ? calls.getClassName(calls.getObjectClass(d3Del)) : nullptr;
                            if (d3Cls && std::strstr(d3Cls, "NavigationBarPlatterRepresentable") != nullptr) {
                                stuckWrapper = d2;
                                stuckParent = d1;
                                break;
                            }
                        }
                    }
                }
            }
        }
        if (!hasVisiblePlatter && stuckWrapper && stuckParent) {
            WithoutLayerActions act(calls);
            if (const auto setOp = reinterpret_cast<SetFlt>(calls.lookup(stuckWrapper, "setOpacity:")))
                setOp(stuckWrapper, calls.selector("setOpacity:"), 1.0f);
            if (calls.callObject(stuckWrapper, "filters"))
                calls.callObjects(stuckWrapper, "setFilters:", nullptr);
            if (const auto setT = reinterpret_cast<SetTransform3D>(calls.lookup(stuckWrapper, "setTransform:"))) {
                CATransform3DLocal id {};
                id.m[0] = id.m[5] = id.m[10] = id.m[15] = 1.0;
                setT(stuckWrapper, calls.selector("setTransform:"), id);
            }
            const auto getB = reinterpret_cast<GetRect>(calls.lookup(stuckParent, "bounds"));
            const auto setF = reinterpret_cast<SetRect>(calls.lookup(stuckWrapper, "setFrame:"));
            if (getB && setF) {
                const auto pb = getB(stuckParent, calls.selector("bounds"));
                if (pb.size.width > 1.0 && pb.size.height > 1.0) {
                    setF(stuckWrapper, calls.selector("setFrame:"), pb);
                }
            }
        }
    }

    void *const layerObjCls = calls.getObjectClass(layer);
    // When the Vulkan GPU supports FramebufferFetch (rasterization-order color
    // attachment access or fragment-shader pixel interlock), let QuartzCore
    // CARenderer execute Apple's native Liquid Glass / CABackdropLayer /
    // CASDFLayer / CAFilter Metal shaders directly without neutralization.
    if (!hm_ca_renderer_supports_native_liquid_glass()) {
    // 1. SwiftUI.SDFLayer (iOS 26/27 Liquid Glass container): synthesize fast
    //    hardware CALayer glass pills with exact geometry, cornerRadius, and tint,
    //    then neutralize nested CASDFLayer/CABackdropLayer so CARenderer runs at 60 FPS.
    const auto hasSdfElementDescendant = [&](auto &self, void *node, int depth) -> bool {
        if (!node || depth > 4) return false;
        const char *cls = calls.getClassName(calls.getObjectClass(node));
        if (cls && std::strcmp(cls, "CASDFElementLayer") == 0) return true;
        void *subs = calls.callObject(node, "sublayers");
        const unsigned long n = subs ? calls.callCount(subs, "count") : 0;
        for (unsigned long i = 0; i < n; ++i) {
            if (self(self, calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), depth + 1))
                return true;
        }
        return false;
    };
    if (delegateClass && (std::strcmp(delegateClass, "UIKit._GlassGroupView") == 0 ||
            std::strcmp(delegateClass, "UIKit.UISDFBackdropView") == 0)) {
        static char kLoggedUiGlassKey = 0;
        static std::atomic<unsigned> uiGlassLogCount {0};
        if (!GetAssociatedObj(layer, &kLoggedUiGlassKey) && uiGlassLogCount.fetch_add(1, std::memory_order_relaxed) < 24) {
            uint8_t one = 1;
            if (void *d = MakeNSDataCopy(calls, &one, sizeof(one)))
                SetAssociatedObj(layer, &kLoggedUiGlassKey, d, 1);
            using GetRect = hm::graphics::CGRect (*)(void *, void *);
            using GetDouble = double (*)(void *, void *);
            const auto getB = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
            const auto getR = reinterpret_cast<GetDouble>(calls.lookup(layer, "cornerRadius"));
            const auto lb = getB ? getB(layer, calls.selector("bounds")) : hm::graphics::CGRect{};
            const double rad = getR ? getR(layer, calls.selector("cornerRadius")) : 0.0;
            std::string anc;
            void *p = calls.callObject(layer, "superlayer");
            for (int u = 0; p && u < 5; ++u) {
                void *pd = calls.callObject(p, "delegate");
                const char *pdc = pd ? calls.getClassName(calls.getObjectClass(pd)) : calls.getClassName(calls.getObjectClass(p));
                if (!anc.empty()) anc += " <- ";
                anc += pdc ? pdc : "?";
                p = calls.callObject(p, "superlayer");
            }
            std::string subInfo;
            auto dumpSubs = [&](auto &self, void *n, int depth) -> void {
                if (!n || depth > 4 || subInfo.size() > 360) return;
                void *ss = calls.callObject(n, "sublayers");
                const unsigned long cnt = ss ? calls.callCount(ss, "count") : 0;
                for (unsigned long i = 0; i < cnt && i < 6 && subInfo.size() <= 360; ++i) {
                    void *c = calls.callObjects(ss, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    const char *cc = c ? calls.getClassName(calls.getObjectClass(c)) : "?";
                    void *cd = c ? calls.callObject(c, "delegate") : nullptr;
                    const char *cdc = cd ? calls.getClassName(calls.getObjectClass(cd)) : "";
                    const auto gb = c ? reinterpret_cast<GetRect>(calls.lookup(c, "bounds")) : nullptr;
                    const auto cb = gb ? gb(c, calls.selector("bounds")) : hm::graphics::CGRect{};
                    char buf[128];
                    std::snprintf(buf, sizeof(buf), "[d%d:%s/%s %.0fx%.0f] ", depth, cc ? cc : "?", cdc ? cdc : "", cb.size.width, cb.size.height);
                    subInfo += buf;
                    self(self, c, depth + 1);
                }
            };
            dumpSubs(dumpSubs, layer, 1);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                "UiGlass l=%{public}s del=%{public}s sz=(%{public}.0fx%{public}.0f) r=%{public}.1f anc=[%{public}s] subs=%{public}s",
                layerClass ? layerClass : "?", delegateClass, lb.size.width, lb.size.height, rad, anc.c_str(), subInfo.c_str());
        }
    }
    const auto hasSdfDescendant = [&](auto &self, void *node, int depth) -> bool {
        if (!node || depth > 5) return false;
        const char *cls = calls.getClassName(calls.getObjectClass(node));
        if (cls && (std::strcmp(cls, "CASDFElementLayer") == 0 ||
                    std::strcmp(cls, "CASDFLayer") == 0 ||
                    std::strcmp(cls, "CABackdropLayer") == 0)) return true;
        void *subs = calls.callObject(node, "sublayers");
        const unsigned long n = subs ? calls.callCount(subs, "count") : 0;
        for (unsigned long i = 0; i < n; ++i) {
            if (self(self, calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), depth + 1))
                return true;
        }
        return false;
    };
    if ((layerClass && std::strcmp(layerClass, "SwiftUI.SDFLayer") == 0) ||
        (delegateClass && std::strcmp(delegateClass, "UIKit._GlassGroupView") == 0 &&
            (GetAssociatedObj(layer, &kGlassProxyContainerKey) != nullptr ||
             hasSdfDescendant(hasSdfDescendant, layer, 0)))) {
        SyncGlassProxyForSDFLayer(calls, layer);
        return;
    }

    // iOS 26 Liquid Glass navigation bar buttons (including the secondary-page
    // top-left back chevron) are wrapped in a SwiftUI._UIInheritedView whose
    // opacity is zeroed while an SDFPortalLayer portals them into CASDFLayer.
    // Because we neutralize CASDFLayer/SDFPortalLayer, restore opacity=1.0 on
    // any visible SwiftUI._UIInheritedView hosting a UIPlatformGlassInteractionView.
    if (delegateClass && std::strcmp(delegateClass, "SwiftUI._UIInheritedView") == 0 &&
            !calls.callCount(layer, "isHidden")) {
        using GetFlt = float (*)(void *, void *);
        using SetFlt = void (*)(void *, void *, float);
        const auto getOp = reinterpret_cast<GetFlt>(calls.lookup(layer, "opacity"));
        if (getOp && getOp(layer, calls.selector("opacity")) < 0.05f) {
            if (void *subs = calls.callObject(layer, "sublayers")) {
                const unsigned long n = calls.callCount(subs, "count");
                for (unsigned long i = 0; i < n && i < 4; ++i) {
                    void *sub = calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    void *sd = sub ? calls.callObject(sub, "delegate") : nullptr;
                    const char *sdCls = sd ? calls.getClassName(calls.getObjectClass(sd)) : nullptr;
                    const char *subLCls = sub ? calls.getClassName(calls.getObjectClass(sub)) : nullptr;
                    if ((sdCls && (std::strstr(sdCls, "UIPlatformGlassInteractionView") != nullptr ||
                                   std::strstr(sdCls, "BarItem") != nullptr ||
                                   std::strstr(sdCls, "Button") != nullptr ||
                                   std::strstr(sdCls, "ImageView") != nullptr)) ||
                        (subLCls && std::strstr(subLCls, "CGDrawingLayer") != nullptr)) {
                        void *ak = calls.callObject(layer, "animationKeys");
                        if (!ak || calls.callCount(ak, "count") == 0) {
                            if (const auto setOp = reinterpret_cast<SetFlt>(calls.lookup(layer, "setOpacity:"))) {
                                WithoutLayerActions opAct(calls);
                                setOp(layer, calls.selector("setOpacity:"), 1.0f);
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    // 2. Standalone CASDFLayer outside SwiftUI.SDFLayer (e.g. UIKit glass chrome):
    //    neutralize SDF effect so CARenderer never aborts on missing SDF shaders,
    //    and keep container CASDFLayers visible when they host real UIKit
    //    sublayers (context menus, tab bar items). Never hide CASDFElementLayer
    //    globally because SwiftUI.SDFLayer reads its geometry in SyncGlassProxy.
    if (layerClass && std::strcmp(layerClass, "CASDFLayer") == 0) {
        // Hidden CASDFLayers inside SwiftUI.SDFLayer are already neutralized by
        // SyncGlassProxy; keep their live `filters` intact for colorMatrix animations.
        if (calls.callCount(layer, "isHidden") && GetAssociatedObj(layer, &kSavedSdfKindKey)) {
            return;
        }
        if (calls.lookup(layer, "effect") && calls.callObject(layer, "effect") && calls.lookup(layer, "setEffect:"))
            calls.callObjects(layer, "setEffect:", nullptr);
        if (calls.callObject(layer, "filters")) calls.callObjects(layer, "setFilters:", nullptr);
        if (calls.callObject(layer, "backgroundFilters")) calls.callObjects(layer, "setBackgroundFilters:", nullptr);
        if (calls.callObject(layer, "compositingFilter")) calls.callObjects(layer, "setCompositingFilter:", nullptr);
        bool hasNonSdfChild = false;
        void *subs = calls.callObject(layer, "sublayers");
        const unsigned long n = subs ? calls.callCount(subs, "count") : 0;
        for (unsigned long i = 0; i < n; ++i) {
            void *sub = calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
            if (!sub) continue;
            const char *scls = calls.getClassName(calls.getObjectClass(sub));
            if (!(scls && std::strcmp(scls, "CASDFElementLayer") == 0)) {
                hasNonSdfChild = true;
            }
        }
        if (!hasNonSdfChild && !calls.callCount(layer, "isHidden")) {
            calls.callObjects(layer, "setHidden:", reinterpret_cast<void *>(1));
        }
        return;
    }

    // 2b. SwiftUI SDFPortalLayer and AnimationKit/MagicMorphView portal layers
    //     set hidesSourceLayer=YES on their targets (e.g. _UIContextMenuListView,
    //     button labels) while morphing into a 0x0 InProcessAnimatableLayer.
    //     Since AnimationKit's _UIUpdateScheduler does not tick here, clear
    //     hidesSourceLayer/sourceLayer and hide those transient morph portals so
    //     context menus and labels stay visible at their model layer!
    if (layerClass && (std::strstr(layerClass, "SDFPortalLayer") != nullptr ||
            std::strstr(layerClass, "InProcessAnimatablePortalLayer") != nullptr ||
            std::strcmp(layerClass, "CAPortalLayer") == 0)) {
        bool isMorphOrSdfPortal = std::strstr(layerClass, "SDFPortalLayer") != nullptr ||
            std::strstr(layerClass, "InProcessAnimatablePortalLayer") != nullptr;
        if (!isMorphOrSdfPortal) {
            void *p = calls.callObject(layer, "superlayer");
            for (int d = 0; p && d < 8; ++d) {
                const char *pcls = calls.getClassName(calls.getObjectClass(p));
                if (pcls && (std::strstr(pcls, "AnimationKit") != nullptr ||
                        std::strstr(pcls, "MagicMorph") != nullptr)) {
                    isMorphOrSdfPortal = true;
                    break;
                }
                if (void *pd = calls.callObject(p, "delegate")) {
                    const char *pdCls = calls.getClassName(calls.getObjectClass(pd));
                    if (pdCls && (std::strstr(pdCls, "MagicMorph") != nullptr ||
                            std::strstr(pdCls, "MorphAnimation") != nullptr ||
                            std::strstr(pdCls, "InProcessLayerAnimation") != nullptr ||
                            std::strstr(pdCls, "Glass") != nullptr ||
                            std::strstr(pdCls, "BarButton") != nullptr ||
                            std::strstr(pdCls, "Search") != nullptr ||
                            std::strcmp(pdCls, "_UILiquidLensView") == 0)) {
                        isMorphOrSdfPortal = true;
                        break;
                    }
                }
                p = calls.callObject(p, "superlayer");
            }
        }
        if (isMorphOrSdfPortal) {
            bool sourceIsTabBar = false;
            if (calls.lookup(layer, "sourceLayer")) {
                if (void *src = calls.callObject(layer, "sourceLayer")) {
                    if (void *sd = calls.callObject(src, "delegate")) {
                        const char *sdCls = calls.getClassName(calls.getObjectClass(sd));
                        if (sdCls && std::strstr(sdCls, "TabBarItemPlatter") != nullptr) {
                            sourceIsTabBar = true;
                        }
                    }
                }
            }
            if (!sourceIsTabBar) {
                if (calls.lookup(layer, "sourceLayer")) {
                    if (void *src = calls.callObject(layer, "sourceLayer")) {
                        using GetFlt = float (*)(void *, void *);
                        using SetFlt = void (*)(void *, void *, float);
                        const auto getOp = reinterpret_cast<GetFlt>(calls.lookup(src, "opacity"));
                        const auto setOp = reinterpret_cast<SetFlt>(calls.lookup(src, "setOpacity:"));
                        if (getOp && setOp && getOp(src, calls.selector("opacity")) < 0.05f) {
                            WithoutLayerActions opAct(calls);
                            setOp(src, calls.selector("setOpacity:"), 1.0f);
                        }
                    }
                }
                if (calls.lookup(layer, "setHidesSourceLayer:"))
                    calls.callObjects(layer, "setHidesSourceLayer:", nullptr);
                if (calls.lookup(layer, "setSourceLayer:"))
                    calls.callObjects(layer, "setSourceLayer:", nullptr);
                if (!calls.callCount(layer, "isHidden"))
                    calls.callObjects(layer, "setHidden:", reinterpret_cast<void *>(1));
            }
            return;
        }
    }

    // 3. Standalone CABackdropLayer (e.g. SwiftUI .ultraThinMaterial/.regularMaterial
    //    or UIKit UIVisualEffectView): replace expensive/unsupported backdrop pass
    //    with a clean frosted fill + specular border at 60 FPS.
    if (layerClass && std::strcmp(layerClass, "CABackdropLayer") == 0) {
        // UIKit's UISDFBackdropView (inside UIKit._GlassGroupView or glass button
        // groups) spans the full container width (e.g. 363x65 editing header or
        // 363x90 tab bar) and relies on child CASDFLayer/CASDFElementLayer shapes
        // to clip it. Synthesize exact per-element glass pills when CASDFLayer is
        // present, or hide wide non-card backdrops so they never draw giant bars.
        if (delegateClass && std::strcmp(delegateClass, "UIKit.UISDFBackdropView") == 0) {
            const bool hasSdfChild = (GetAssociatedObj(layer, &kGlassProxyContainerKey) != nullptr) ||
                hasSdfElementDescendant(hasSdfElementDescendant, layer, 0);
            if (hasSdfChild) {
                SyncGlassProxyForSDFLayer(calls, layer);
                return;
            }
            if (calls.callCount(layer, "isHidden")) return;
            using GetRect = hm::graphics::CGRect (*)(void *, void *);
            const auto getB = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
            const auto lb = getB ? getB(layer, calls.selector("bounds")) : hm::graphics::CGRect{};
            bool isMaterialCard = false;
            void *sup = calls.callObject(layer, "superlayer");
            for (int u = 0; sup && u < 4; ++u) {
                if (void *sd = calls.callObject(sup, "delegate")) {
                    const char *sdCls = calls.getClassName(calls.getObjectClass(sd));
                    if (sdCls && (std::strstr(sdCls, "_UIMaterialDefinitionView") != nullptr ||
                            std::strstr(sdCls, "_UIAlertBackground") != nullptr)) {
                        isMaterialCard = true;
                        break;
                    }
                }
                sup = calls.callObject(sup, "superlayer");
            }
            // Never allow a full-width UIKit.UISDFBackdropView (e.g. 363x65 editing header)
            // without CASDFElementLayer pills to draw a giant top-bar capsule.
            if (lb.size.width > 350.0 && lb.size.height > 44.0) {
                if (calls.lookup(layer, "setEnabled:"))
                    calls.callObjects(layer, "setEnabled:", nullptr);
                if (calls.callObject(layer, "filters")) calls.callObjects(layer, "setFilters:", nullptr);
                if (calls.callObject(layer, "backgroundFilters")) calls.callObjects(layer, "setBackgroundFilters:", nullptr);
                if (calls.callObject(layer, "compositingFilter")) calls.callObjects(layer, "setCompositingFilter:", nullptr);
                calls.callObjects(layer, "setHidden:", reinterpret_cast<void *>(1));
                return;
            }
            if (!isMaterialCard && lb.size.width > 300.0 && lb.size.height > 70.0) {
                if (calls.lookup(layer, "setEnabled:"))
                    calls.callObjects(layer, "setEnabled:", nullptr);
                if (calls.callObject(layer, "filters")) calls.callObjects(layer, "setFilters:", nullptr);
                if (calls.callObject(layer, "backgroundFilters")) calls.callObjects(layer, "setBackgroundFilters:", nullptr);
                if (calls.callObject(layer, "compositingFilter")) calls.callObjects(layer, "setCompositingFilter:", nullptr);
                calls.callObjects(layer, "setHidden:", reinterpret_cast<void *>(1));
                return;
            }
        }
        if (calls.callCount(layer, "isHidden")) return;
        const bool darkMode = IsLayerDarkMode(calls, layer);
        struct CachedBackdropFilterInfo {
            GuestColorMatrix mat;
            uint8_t hasMat;
            uint8_t hasGlassBg;
            uint8_t hasVib;
            uint8_t pad;
        };
        static char kBackdropFilterCacheKey = 0;
        GuestColorMatrix mat {};
        bool hasGlassBg = false, hasVib = false, hasMat = false;
        void *liveFilters = calls.callObject(layer, "filters");
        if (liveFilters) {
            hasMat = ExtractColorMatrixFromFilters(calls, liveFilters, mat, hasGlassBg, hasVib);
            CachedBackdropFilterInfo info {mat, uint8_t(hasMat), uint8_t(hasGlassBg), uint8_t(hasVib), 0};
            if (void *hd = MakeNSDataCopy(calls, &info, sizeof(info)))
                SetAssociatedObj(layer, &kBackdropFilterCacheKey, hd, 1);
        } else if (void *hd = GetAssociatedObj(layer, &kBackdropFilterCacheKey)) {
            CachedBackdropFilterInfo info {};
            if (ReadNSDataBytes(calls, hd, &info, sizeof(info))) {
                mat = info.mat;
                hasMat = info.hasMat != 0;
                hasGlassBg = info.hasGlassBg != 0;
                hasVib = info.hasVib != 0;
            }
        }
        if (calls.lookup(layer, "setEnabled:"))
            calls.callObjects(layer, "setEnabled:", nullptr);
        if (calls.callObject(layer, "filters")) calls.callObjects(layer, "setFilters:", nullptr);
        if (calls.callObject(layer, "backgroundFilters")) calls.callObjects(layer, "setBackgroundFilters:", nullptr);
        if (calls.callObject(layer, "compositingFilter")) calls.callObjects(layer, "setCompositingFilter:", nullptr);

        // Hide CABackdropLayer when a parent SwiftUI.SDFLayer already synthesizes
        // Liquid Glass proxy pills for it, OR when it is inside a _UILiquidLensView
        // (e.g. UISegmentedControl active pill after switching segments — otherwise
        // the child glass backdrop darkens the bottom half of the selected pill).
        bool insideSdfHost = false;
        bool insideLiquidLens = false;
        bool insideSheet = false;
        bool insideNavBar = delegateClass && (
            std::strstr(delegateClass, "ScrollEdge") != nullptr ||
            std::strstr(delegateClass, "BarBackground") != nullptr ||
            std::strstr(delegateClass, "NavigationBar") != nullptr);
        bool insideAlertCard = false;
        void *p = calls.callObject(layer, "superlayer");
        for (int d = 0; p && d < 12; ++d) {
            const char *pcls = calls.getClassName(calls.getObjectClass(p));
            if (pcls && std::strcmp(pcls, "SwiftUI.SDFLayer") == 0) {
                insideSdfHost = true;
            }
            if (void *pd = calls.callObject(p, "delegate")) {
                const char *pdCls = calls.getClassName(calls.getObjectClass(pd));
                if (pdCls && std::strcmp(pdCls, "_UILiquidLensView") == 0) {
                    insideLiquidLens = true;
                }
                if (pdCls && std::strcmp(pdCls, "_UIDropShadowClippingView") == 0) {
                    insideSheet = true;
                }
                if (pdCls && (std::strstr(pdCls, "_UIAlertBackground") != nullptr ||
                        std::strstr(pdCls, "_UIMaterialDefinitionView") != nullptr)) {
                    insideAlertCard = true;
                }
                if (pdCls && (std::strstr(pdCls, "NavigationBar") != nullptr ||
                        std::strstr(pdCls, "BarBackground") != nullptr ||
                        std::strstr(pdCls, "ScrollEdge") != nullptr ||
                        std::strstr(pdCls, "Pocket") != nullptr)) {
                    insideNavBar = true;
                }
            }
            p = calls.callObject(p, "superlayer");
        }
        if ((hasGlassBg && insideSdfHost) || insideLiquidLens) {
            calls.callObjects(layer, "setHidden:", reinterpret_cast<void *>(1));
            return;
        }
        using GetDouble = double (*)(void *, void *);
        using GetRect = hm::graphics::CGRect (*)(void *, void *);
        const auto getBounds = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
        const auto lb = getBounds ? getBounds(layer, calls.selector("bounds")) : hm::graphics::CGRect{};
        const auto getR = reinterpret_cast<GetDouble>(calls.lookup(layer, "cornerRadius"));
        double rad = getR ? getR(layer, calls.selector("cornerRadius")) : 0.0;
        if (rad <= 0.0) {
            if (void *mask = calls.callObject(layer, "mask")) {
                if (const auto getMR = reinterpret_cast<GetDouble>(calls.lookup(mask, "cornerRadius")))
                    rad = getMR(mask, calls.selector("cornerRadius"));
            }
        }
        if (rad <= 0.0) {
            void *sup = calls.callObject(layer, "superlayer");
            for (int d = 0; sup && d < 3 && rad <= 0.0; ++d) {
                if (const auto getSupR = reinterpret_cast<GetDouble>(calls.lookup(sup, "cornerRadius")))
                    rad = getSupR(sup, calls.selector("cornerRadius"));
                sup = calls.callObject(sup, "superlayer");
            }
        }
        // Compact pill-shaped backdrop (e.g. iOS 26 UITabBar active selection lens)
        // sits in front of the active tab icon: render as crystal-clear Liquid Glass
        // pill so the icon remains crisp inside a refractive specular capsule.
        const bool isCompactLens = lb.size.width > 20.0 && lb.size.width <= 150.0 &&
                                   lb.size.height > 18.0 && lb.size.height <= 80.0;
        const bool useLiquidGlass = hasGlassBg || isCompactLens || insideAlertCard;
        if (insideAlertCard && rad <= 0.0) {
            rad = 34.0;
        } else if (useLiquidGlass && rad <= 0.0 && lb.size.height > 0.0) {
            rad = std::min(lb.size.width, lb.size.height) * 0.5;
        }
        float r = darkMode ? 0.22f : 0.96f;
        float g = darkMode ? 0.22f : 0.96f;
        float b = darkMode ? 0.24f : 0.98f;
        float a = isCompactLens ? (darkMode ? 0.18f : 0.22f)
                                : (insideAlertCard ? (darkMode ? 0.56f : 0.68f)
                                : (hasGlassBg ? (darkMode ? 0.28f : 0.36f)
                                              : (darkMode ? 0.38f : 0.46f)));
        if (hasMat && !isCompactLens) {
            const float bg = darkMode ? 0.08f : 0.96f;
            r = std::clamp(mat.m[0] * bg + mat.m[4], darkMode ? 0.14f : 0.88f, darkMode ? 0.35f : 0.99f);
            g = std::clamp(mat.m[6] * bg + mat.m[9], darkMode ? 0.14f : 0.88f, darkMode ? 0.35f : 0.99f);
            b = std::clamp(mat.m[12] * bg + mat.m[14], darkMode ? 0.15f : 0.90f, darkMode ? 0.37f : 0.99f);
            a = std::clamp((mat.m[18] + mat.m[19]) * 0.48f, 0.26f, 0.52f);
        }
        // Navigation bar / scroll-edge wide backdrop sits behind large-title headings
        // ("Start", "Operating System", "Settings"): on iOS 26 at scroll top, the
        // navigation bar backdrop is transparent so the large-title area blends
        // seamlessly with the page/sheet background without a grey band or blurred halo.
        const bool isWideNavBackdrop = insideNavBar && !useLiquidGlass && lb.size.width > 240.0;
        if (isWideNavBackdrop) {
            calls.callObjects(layer, "setHidden:", reinterpret_cast<void *>(1));
            return;
        }
        const bool isFlatDarkIcon = darkMode && lb.size.width <= 58.0 && lb.size.height <= 58.0 &&
            std::fabs(lb.size.width - lb.size.height) <= 4.0 &&
            r < 0.28f && g < 0.28f && b < 0.28f;
        const uint32_t bdFlags = isFlatDarkIcon ? 1u : 0u;
        if (InstallGpuGlassSentinel(calls, layer, rad, useLiquidGlass ? 1u : 0u, r, g, b, a, darkMode, bdFlags)) {
            const bool needDisable = calls.lookup(layer, "setEnabled:") && calls.callCount(layer, "isEnabled");
            const bool needClearFilters = calls.callObject(layer, "filters") != nullptr;
            const bool needClearBgFilters = calls.callObject(layer, "backgroundFilters") != nullptr;
            if (needDisable || needClearFilters || needClearBgFilters) {
                WithoutLayerActions actions(calls);
                if (needDisable) calls.callObjects(layer, "setEnabled:", nullptr);
                if (needClearFilters) calls.callObjects(layer, "setFilters:", nullptr);
                if (needClearBgFilters) calls.callObjects(layer, "setBackgroundFilters:", nullptr);
            }
            return;
        }
        const uint64_t fp = (darkMode ? 1ULL : 0ULL) |
            (static_cast<uint64_t>(std::lround(r * 255.0f)) << 8) |
            (static_cast<uint64_t>(std::lround(g * 255.0f)) << 16) |
            (static_cast<uint64_t>(std::lround(b * 255.0f)) << 24) |
            (static_cast<uint64_t>(std::lround(a * 255.0f)) << 32);
        uint64_t prevFp = 0;
        if (void *hd = GetAssociatedObj(layer, &kBackdropHashKey)) {
            if (ReadNSDataBytes(calls, hd, &prevFp, sizeof(prevFp)) && prevFp == fp) return;
        }
        WithoutLayerActions actions(calls);
        const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
        if (void *bgCol = CreateSRGBColor(r, g, b, a)) {
            calls.callObjects(layer, "setBackgroundColor:", bgCol);
            if (rel) rel(bgCol);
        }
        using SetDouble = void (*)(void *, void *, double);
        if (const auto setBW = reinterpret_cast<SetDouble>(calls.lookup(layer, "setBorderWidth:")))
            setBW(layer, calls.selector("setBorderWidth:"), 0.75);
        if (void *bc = CreateSRGBColor(darkMode ? 1.0f : 0.0f, darkMode ? 1.0f : 0.0f, darkMode ? 1.0f : 0.0f,
                darkMode ? 0.14f : 0.08f)) {
            calls.callObjects(layer, "setBorderColor:", bc);
            if (rel) rel(bc);
        }
        if (void *hd = MakeNSDataCopy(calls, &fp, sizeof(fp)))
            SetAssociatedObj(layer, &kBackdropHashKey, hd, 1);
        return;
    }

    // 4. Preserve vibrantColorMatrix / colorMatrix on foreground glyph & shape layers
    //    before stripping only glass/vibrant CAFilters; keep ordinary non-glass
    //    CAFilters intact so Apple's CARenderer renders them natively (e.g.
    //    Settings Apple Account dotted logo).
    if (layerClass && std::strcmp(layerClass, "CASDFLayer") == 0) return;
    void *const selFlts = calls.selector("filters");
    void *const selBgFlts = calls.selector("backgroundFilters");
    void *const selCompFlt = calls.selector("compositingFilter");
    if (void *filters = calls.callObjectFast(layer, layerObjCls, selFlts)) {
        GuestColorMatrix mat {};
        bool hasGlassBg = false, hasVib = false, hasUnsupported = false;
        const bool hasColorMat = ExtractColorMatrixFromFilters(calls, filters, mat, hasGlassBg, hasVib, &hasUnsupported);
        if (hasColorMat) {
            ApplyVibrantMatrixToLayer(calls, layer, mat);
        }
        if (hasGlassBg || hasVib || hasColorMat || hasUnsupported) {
            calls.callObjects(layer, "setFilters:", nullptr);
        }
    }
    if (calls.callObjectFast(layer, layerObjCls, selBgFlts))
        calls.callObjects(layer, "setBackgroundFilters:", nullptr);
    if (calls.callObjectFast(layer, layerObjCls, selCompFlt))
        calls.callObjects(layer, "setCompositingFilter:", nullptr);
    } // !hm_ca_renderer_supports_native_liquid_glass()

    // Fix SwiftUI interactive glass button press highlight (unmasked opaque white UIView
    // CALayer with cornerRadius=0, contents=nil, sublayers=0 that normally relies on a
    // neutralized CASDFLayer destIn mask): clip to a circle and soften to a translucent
    // Liquid Glass press glow so circular buttons never turn into opaque white squares.
    if (layerClass && std::strcmp(layerClass, "CALayer") == 0 &&
        delegateClass && std::strcmp(delegateClass, "UIView") == 0 &&
        !calls.callCount(layer, "isHidden") &&
        !calls.callObject(layer, "contents") && !calls.callObject(layer, "mask")) {
        void *subs = calls.callObject(layer, "sublayers");
        if (!subs || calls.callCount(subs, "count") == 0) {
            void *bg = calls.callObject(layer, "backgroundColor");
            float br = 0, bgc = 0, bb = 0, ba = 0;
            if (bg && ReadCGColorRGBA(bg, br, bgc, bb, ba) &&
                br > 0.90f && bgc > 0.90f && bb > 0.90f && ba > 0.50f) {
                using GetRect = hm::graphics::CGRect (*)(void *, void *);
                using GetDouble = double (*)(void *, void *);
                using SetDouble = void (*)(void *, void *, double);
                const auto getB = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
                const auto getR = reinterpret_cast<GetDouble>(calls.lookup(layer, "cornerRadius"));
                const auto b = getB ? getB(layer, calls.selector("bounds")) : hm::graphics::CGRect{};
                const double rad = getR ? getR(layer, calls.selector("cornerRadius")) : 0.0;
                if (rad < 2.0 && b.size.width >= 36.0 && b.size.width <= 160.0 &&
                    b.size.height >= 32.0 && b.size.height <= 130.0 &&
                    (std::fabs(b.size.width - b.size.height) <= 12.0 || b.size.width <= b.size.height * 2.6)) {
                    WithoutLayerActions actions(calls);
                    if (const auto setR = reinterpret_cast<SetDouble>(calls.lookup(layer, "setCornerRadius:")))
                        setR(layer, calls.selector("setCornerRadius:"), std::min(b.size.width, b.size.height) * 0.5);
                    if (calls.lookup(layer, "setMasksToBounds:"))
                        calls.callObjects(layer, "setMasksToBounds:", reinterpret_cast<void *>(1));
                    const bool dark = IsLayerDarkMode(calls, layer);
                    if (void *softWhite = CreateSRGBColor(1.0f, 1.0f, 1.0f, dark ? 0.22f : 0.28f)) {
                        calls.callObjects(layer, "setBackgroundColor:", softWhite);
                        if (const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease")))
                            rel(softWhite);
                    }
                }
            }
        }
    }

    // In iOS 26/27 Liquid Glass, UISwitch, UISegmentedControl, and UITabBar
    // use _UILiquidLensView as their pill thumb/selection lens. Keep UISwitch
    // knobs crisp opaque white, while styling non-switch lenses (e.g.
    // UISegmentedControl active pill) with native dark/light translucent gray
    // so white segment labels remain readable in Dark Mode.
    if (delegateClass && std::strcmp(delegateClass, "_UILiquidLensView") == 0) {
        using GetRect = hm::graphics::CGRect (*)(void *, void *);
        using SetDouble = void (*)(void *, void *, double);
        const auto getB = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
        const auto b = getB ? getB(layer, calls.selector("bounds")) : hm::graphics::CGRect{};
        if (b.size.width > 4.0 && b.size.height > 4.0 && b.size.width <= 160.0 && b.size.height <= 64.0) {
            bool isSwitchThumb = false;
            bool isSegmentedLens = false;
            void *sup = calls.callObject(layer, "superlayer");
            for (int d = 0; sup && d < 8; ++d) {
                if (void *sd = calls.callObject(sup, "delegate")) {
                    const char *scls = calls.getClassName(calls.getObjectClass(sd));
                    if (scls) {
                        if (std::strstr(scls, "Switch") != nullptr) {
                            isSwitchThumb = true;
                            break;
                        }
                        if (std::strstr(scls, "Segment") != nullptr) {
                            isSegmentedLens = true;
                            break;
                        }
                    }
                }
                sup = calls.callObject(sup, "superlayer");
            }
            WithoutLayerActions actions(calls);
            const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
            const bool darkMode = IsLayerDarkMode(calls, layer);
            float bgR = 1.0f, bgG = 1.0f, bgB = 1.0f, bgA = 0.98f;
            if (isSwitchThumb) {
                bgR = 1.0f; bgG = 1.0f; bgB = 1.0f; bgA = 0.98f;
            } else if (isSegmentedLens) {
                bgR = darkMode ? 0.46f : 1.0f;
                bgG = darkMode ? 0.46f : 1.0f;
                bgB = darkMode ? 0.50f : 1.0f;
                bgA = darkMode ? 0.56f : 0.92f;
            } else {
                // UITabBar / floating platter selection lens: in native iOS 26
                // Dark Mode, the active tab pill is a crisp dark recess (~#090909)
                // inside the lighter charcoal floating tab bar capsule (~#1F1F1F).
                bgR = darkMode ? 0.025f : 0.0f;
                bgG = darkMode ? 0.025f : 0.0f;
                bgB = darkMode ? 0.028f : 0.0f;
                bgA = darkMode ? 0.90f : 0.08f;
            }
            if (void *bg = CreateSRGBColor(bgR, bgG, bgB, bgA)) {
                calls.callObjects(layer, "setBackgroundColor:", bg);
                if (rel) rel(bg);
            }
            if (const auto setR = reinterpret_cast<SetDouble>(calls.lookup(layer, "setCornerRadius:")))
                setR(layer, calls.selector("setCornerRadius:"), b.size.height * 0.5);
            if (const auto setBW = reinterpret_cast<SetDouble>(calls.lookup(layer, "setBorderWidth:")))
                setBW(layer, calls.selector("setBorderWidth:"), (isSwitchThumb || isSegmentedLens) ? 0.5 : 0.0);
            const float bdR = (!isSwitchThumb && darkMode) ? 1.0f : 0.0f;
            const float bdA = (!isSwitchThumb && darkMode) ? 0.14f : 0.10f;
            if (void *bc = CreateSRGBColor(bdR, bdR, bdR, bdA)) {
                calls.callObjects(layer, "setBorderColor:", bc);
                if (rel) rel(bc);
            }
        }
    }

    // Style iOS 26 floating UITabBar capsules (UIKit._UITabBarItemPlatterView:
    // both the main tab bar pill and the floating circular Search button) with
    // real GPU Liquid Glass, and reveal the red/accent-tinted SelectedContentView
    // button underneath _UILiquidLensView by hiding only the matching unselected
    // _UITabButton in ContentView (replacing the stripped DestOutView punchout).
    if (delegateClass && std::strcmp(delegateClass, "UIKit._UITabBarItemPlatterView") == 0 &&
            layerClass && std::strcmp(layerClass, "_UIMultiLayer") != 0) {
        using GetRect = hm::graphics::CGRect (*)(void *, void *);
        using SetDouble = void (*)(void *, void *, double);
        const auto getB = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
        const auto b = getB ? getB(layer, calls.selector("bounds")) : hm::graphics::CGRect{};
        if (b.size.width > 40.0 && b.size.height > 40.0 && b.size.height <= 80.0) {
            const bool darkMode = IsLayerDarkMode(calls, layer);
            const double rad = std::min(b.size.width, b.size.height) * 0.5;
            WithoutLayerActions actions(calls);
            if (const auto setR = reinterpret_cast<SetDouble>(calls.lookup(layer, "setCornerRadius:")))
                setR(layer, calls.selector("setCornerRadius:"), rad);
            InstallGpuGlassSentinel(calls, layer, rad, 1 /* Liquid Glass */,
                darkMode ? 0.22f : 0.96f, darkMode ? 0.22f : 0.96f, darkMode ? 0.24f : 0.98f,
                darkMode ? 0.38f : 0.48f, darkMode, 0u);

            // Sync selected tab tint: find SelectedContentView, _UILiquidLensView,
            // and ContentView among sublayers. Hide only the matching unselected
            // button in ContentView and keep SelectedContentView above the lens
            // (with only the active button visible) so the accent-colored icon &
            // label render crisp on top of the active pill, matching iOS 26.
            void *subs = calls.callObject(layer, "sublayers");
            const unsigned long sc = subs ? calls.callCount(subs, "count") : 0;
            void *selectedLayer = nullptr;
            void *lensLayer = nullptr;
            void *contentLayer = nullptr;
            for (unsigned long i = 0; i < sc; ++i) {
                void *sub = calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                if (!sub) continue;
                void *sd = calls.callObject(sub, "delegate");
                const char *sdCls = sd ? calls.getClassName(calls.getObjectClass(sd)) : nullptr;
                if (!sdCls) continue;
                if (std::strcmp(sdCls, "_UILiquidLensView") == 0) {
                    lensLayer = sub;
                } else if (std::strstr(sdCls, "SelectedContentView") != nullptr) {
                    selectedLayer = sub;
                } else if (std::strstr(sdCls, "ContentView") != nullptr) {
                    contentLayer = sub;
                }
            }
            if (lensLayer && contentLayer) {
                const auto getF = reinterpret_cast<GetRect>(calls.lookup(lensLayer, "frame"));
                const auto lf = getF ? getF(lensLayer, calls.selector("frame")) : hm::graphics::CGRect{};
                const double lensCenterX = lf.origin.x + lf.size.width * 0.5;
                if (selectedLayer) {
                    using SetFloat = void (*)(void *, void *, float);
                    if (calls.callCount(lensLayer, "isHidden") != 0) {
                        calls.callObjects(lensLayer, "setHidden:", reinterpret_cast<void *>(0));
                    }
                    if (const auto setOp = reinterpret_cast<SetFloat>(calls.lookup(lensLayer, "setOpacity:"))) {
                        setOp(lensLayer, calls.selector("setOpacity:"), 1.0f);
                    }
                    if (const auto setZ = reinterpret_cast<SetDouble>(calls.lookup(lensLayer, "setZPosition:"))) {
                        setZ(lensLayer, calls.selector("setZPosition:"), 1.0);
                    }
                    if (const auto setZ = reinterpret_cast<SetDouble>(calls.lookup(selectedLayer, "setZPosition:"))) {
                        setZ(selectedLayer, calls.selector("setZPosition:"), 100.0);
                    }
                    if (const auto setOp = reinterpret_cast<SetFloat>(calls.lookup(selectedLayer, "setOpacity:"))) {
                        setOp(selectedLayer, calls.selector("setOpacity:"), 1.0f);
                    }
                    if (calls.lookup(layer, "insertSublayer:below:")) {
                        calls.callObjects(layer, "insertSublayer:below:", lensLayer, selectedLayer);
                    }
                    // Ensure the dark recessed pill actually renders even if UIKit
                    // leaves _UILiquidLensView's own layer transparent or hidden.
                    {
                        const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
                        const float lR = darkMode ? 0.025f : 0.0f;
                        const float lG = darkMode ? 0.025f : 0.0f;
                        const float lB = darkMode ? 0.028f : 0.0f;
                        const float lA = darkMode ? 0.90f : 0.08f;
                        if (void *bg = CreateSRGBColor(lR, lG, lB, lA)) {
                            calls.callObjects(lensLayer, "setBackgroundColor:", bg);
                            if (rel) rel(bg);
                        }
                        if (const auto setR = reinterpret_cast<SetDouble>(calls.lookup(lensLayer, "setCornerRadius:")))
                            setR(lensLayer, calls.selector("setCornerRadius:"), lf.size.height * 0.5);
                        if (calls.lookup(lensLayer, "setMasksToBounds:"))
                            calls.callObjects(lensLayer, "setMasksToBounds:", reinterpret_cast<void *>(1));
                    }
                    // Resolve the enclosing UITabBar's active tintColor (or window.tintColor)
                    // so the selected tab icon and label render in the app's real active color.
                    void *activeTint = nullptr;
                    void *tabSup = calls.callObject(layer, "superlayer");
                    for (int td = 0; tabSup && td < 8 && !activeTint; ++td) {
                        if (void *tdel = calls.callObject(tabSup, "delegate")) {
                            const char *tdCls = calls.getClassName(calls.getObjectClass(tdel));
                            if (tdCls && std::strcmp(tdCls, "UITabBar") == 0) {
                                activeTint = calls.callObject(tdel, "tintColor");
                                break;
                            }
                        }
                        tabSup = calls.callObject(tabSup, "superlayer");
                    }
                    if (!activeTint) {
                        if (void *win = reinterpret_cast<void *>(CurrentSession().g_establishedWindow.load(std::memory_order_acquire))) {
                            activeTint = calls.callObject(win, "tintColor");
                        }
                    }
                    void *activeCGColor = activeTint ? calls.callObject(activeTint, "CGColor") : nullptr;
                    const auto applyActiveTint = [&](auto &self, void *node, int depth) -> void {
                        if (!node || depth > 8) return;
                        if (const auto setNOp = reinterpret_cast<SetFloat>(calls.lookup(node, "setOpacity:"))) {
                            setNOp(node, calls.selector("setOpacity:"), 1.0f);
                        }
                        bool isImageView = false;
                        if (void *nd = calls.callObject(node, "delegate")) {
                            const char *ndCls = calls.getClassName(calls.getObjectClass(nd));
                            if (ndCls && std::strstr(ndCls, "ImageView") != nullptr) {
                                isImageView = true;
                                if (activeTint && calls.lookup(nd, "setTintColor:")) {
                                    calls.callObjects(nd, "setTintColor:", activeTint);
                                }
                            } else if (activeTint && calls.lookup(nd, "setTextColor:") && calls.lookup(nd, "textColor")) {
                                if (activeCGColor && calls.lookup(node, "setContentsMultiplyColor:")) {
                                    calls.callObjects(node, "setContentsMultiplyColor:", activeCGColor);
                                }
                            }
                        }
                        if (activeCGColor && !isImageView && depth > 0 &&
                                calls.lookup(node, "setContentsMultiplyColor:") &&
                                calls.callObject(node, "contents") != nullptr) {
                            calls.callObjects(node, "setContentsMultiplyColor:", activeCGColor);
                        }
                        if (activeCGColor && calls.lookup(node, "contentsMultiplyColor") &&
                                calls.callObject(node, "contentsMultiplyColor") &&
                                calls.lookup(node, "setContentsMultiplyColor:")) {
                            calls.callObjects(node, "setContentsMultiplyColor:", activeCGColor);
                        }
                        if (void *nsubs = calls.callObject(node, "sublayers")) {
                            const unsigned long nsc = calls.callCount(nsubs, "count");
                            for (unsigned long ni = 0; ni < nsc; ++ni) {
                                self(self, calls.callObjects(nsubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(ni)), depth + 1);
                            }
                        }
                    };
                    void *sbtns = calls.callObject(selectedLayer, "sublayers");
                    const unsigned long sbc = sbtns ? calls.callCount(sbtns, "count") : 0;
                    for (unsigned long bi = 0; bi < sbc; ++bi) {
                        void *btn = calls.callObjects(sbtns, "objectAtIndexedSubscript:", reinterpret_cast<void *>(bi));
                        if (!btn) continue;
                        const auto getBF = reinterpret_cast<GetRect>(calls.lookup(btn, "frame"));
                        const auto bf = getBF ? getBF(btn, calls.selector("frame")) : hm::graphics::CGRect{};
                        const double btnCenterX = bf.origin.x + bf.size.width * 0.5;
                        const bool isSelected = std::fabs(btnCenterX - lensCenterX) < (bf.size.width * 0.45);
                        const bool curHidden = calls.callCount(btn, "isHidden") != 0;
                        if (curHidden == isSelected) {
                            calls.callObjects(btn, "setHidden:", reinterpret_cast<void *>(isSelected ? 0 : 1));
                        }
                        if (isSelected && activeTint) {
                            applyActiveTint(applyActiveTint, btn, 0);
                        }
                    }
                }
                void *btns = calls.callObject(contentLayer, "sublayers");
                const unsigned long bc = btns ? calls.callCount(btns, "count") : 0;
                for (unsigned long bi = 0; bi < bc; ++bi) {
                    void *btn = calls.callObjects(btns, "objectAtIndexedSubscript:", reinterpret_cast<void *>(bi));
                    if (!btn) continue;
                    const auto getBF = reinterpret_cast<GetRect>(calls.lookup(btn, "frame"));
                    const auto bf = getBF ? getBF(btn, calls.selector("frame")) : hm::graphics::CGRect{};
                    const double btnCenterX = bf.origin.x + bf.size.width * 0.5;
                    const bool isSelected = selectedLayer && std::fabs(btnCenterX - lensCenterX) < (bf.size.width * 0.45);
                    const bool curHidden = calls.callCount(btn, "isHidden") != 0;
                    if (curHidden != isSelected) {
                        calls.callObjects(btn, "setHidden:", reinterpret_cast<void *>(isSelected ? 1 : 0));
                    }
                }
            }
        }
    }

    // Style UIAlertController's _UIDimmingKnockoutBackdropView (iOS <= 18) and
    // _UIAlertBackground (iOS 26 Liquid Glass) with a crisp GPU-blurred frosted
    // rounded card because native backboardd/SDF knockout renders transparent here.
    if (delegateClass && (std::strcmp(delegateClass, "_UIDimmingKnockoutBackdropView") == 0 ||
            std::strcmp(delegateClass, "_UIAlertBackground") == 0) &&
            layerClass && std::strcmp(layerClass, "_UIMultiLayer") != 0) {
        using GetRect = hm::graphics::CGRect (*)(void *, void *);
        using SetDouble = void (*)(void *, void *, double);
        const auto getB = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
        const auto b = getB ? getB(layer, calls.selector("bounds")) : hm::graphics::CGRect{};
        if (b.size.width > 40.0 && b.size.height > 20.0) {
            const bool isIos26Alert = std::strcmp(delegateClass, "_UIAlertBackground") == 0;
            const double cardRadius = isIos26Alert ? 34.0 : 14.0;
            const bool darkMode = IsLayerDarkMode(calls, layer);
            WithoutLayerActions actions(calls);
            if (const auto setR = reinterpret_cast<SetDouble>(calls.lookup(layer, "setCornerRadius:")))
                setR(layer, calls.selector("setCornerRadius:"), cardRadius);
            if (calls.lookup(layer, "setCornerCurve:")) {
                if (void *curve = calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
                        const_cast<char *>("continuous"))) {
                    calls.callObjects(layer, "setCornerCurve:", curve);
                }
            }
            if (calls.lookup(layer, "setMasksToBounds:"))
                calls.callObjects(layer, "setMasksToBounds:", reinterpret_cast<void *>(1));
            // Ensure the alert's dimming scrim sibling inside UITransitionView is visible
            // when presented over a modal sheet (otherwise the sheet stays full brightness).
            if (isIos26Alert) {
                void *anc = calls.callObject(layer, "superlayer");
                for (int u = 0; anc && u < 7; ++u) {
                    if (void *ad = calls.callObject(anc, "delegate")) {
                        const char *adCls = calls.getClassName(calls.getObjectClass(ad));
                        if (adCls && std::strcmp(adCls, "UITransitionView") == 0) {
                            void *tSubs = calls.callObject(anc, "sublayers");
                            const unsigned long tCnt = tSubs ? calls.callCount(tSubs, "count") : 0;
                            if (tCnt >= 2) {
                                void *scrim = calls.callObjects(tSubs, "objectAtIndexedSubscript:", nullptr);
                                if (scrim && !calls.callCount(scrim, "isHidden")) {
                                    const auto sb = getB ? getB(scrim, calls.selector("bounds")) : hm::graphics::CGRect{};
                                    if (sb.size.width > 300.0 && sb.size.height > 600.0) {
                                        using SetFlt = void (*)(void *, void *, float);
                                        if (const auto setOp = reinterpret_cast<SetFlt>(calls.lookup(scrim, "setOpacity:")))
                                            setOp(scrim, calls.selector("setOpacity:"), 1.0f);
                                        if (!calls.callObject(scrim, "backgroundColor")) {
                                            const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
                                            if (void *dimCol = CreateSRGBColor(0.0f, 0.0f, 0.0f, 0.22f)) {
                                                calls.callObjects(scrim, "setBackgroundColor:", dimCol);
                                                if (rel) rel(dimCol);
                                            }
                                        }
                                    }
                                }
                            }
                            break;
                        }
                    }
                    anc = calls.callObject(anc, "superlayer");
                }
            }
            // Flag 16 marks the alert card as above any modal sheet occluder so
            // TryRunInlineGlassDraw does not cull it when presented over a sheet.
            // Use Frosted Blur (kind=0) with higher opacity so underlying sheet
            // text never bleeds through the alert title/message.
            if (!InstallGpuGlassSentinel(calls, layer, cardRadius, 0u /* Frosted Blur */,
                    darkMode ? 0.16f : 0.96f, darkMode ? 0.16f : 0.96f, darkMode ? 0.18f : 0.98f,
                    darkMode ? 0.88f : 0.94f, darkMode, 16u)) {
                const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
                if (void *bg = CreateSRGBColor(darkMode ? 0.16f : 0.96f, darkMode ? 0.16f : 0.96f,
                        darkMode ? 0.18f : 0.98f, darkMode ? 0.94f : 0.96f)) {
                    calls.callObjects(layer, "setBackgroundColor:", bg);
                    if (rel) rel(bg);
                }
            }
        }
    }
    if (delegateClass && std::strcmp(delegateClass, "_UIAlertControllerInterfaceActionGroupView") == 0 &&
            layerClass && std::strcmp(layerClass, "_UIMultiLayer") != 0) {
        using GetDouble = double (*)(void *, void *);
        using SetDouble = void (*)(void *, void *, double);
        const auto getR = reinterpret_cast<GetDouble>(calls.lookup(layer, "cornerRadius"));
        const double curR = getR ? getR(layer, calls.selector("cornerRadius")) : 0.0;
        if (curR < 1.0) {
            WithoutLayerActions actions(calls);
            if (const auto setR = reinterpret_cast<SetDouble>(calls.lookup(layer, "setCornerRadius:")))
                setR(layer, calls.selector("setCornerRadius:"), 14.0);
            if (calls.lookup(layer, "setMasksToBounds:"))
                calls.callObjects(layer, "setMasksToBounds:", reinterpret_cast<void *>(1));
        }
    }

    // Style _UIContextMenuListView with real GPU Liquid Glass (frosted backdrop
    // blur + specular rim + 26pt continuous corners) matching native iOS 26.
    if (delegateClass && std::strcmp(delegateClass, "_UIContextMenuListView") == 0 &&
            layerClass && std::strcmp(layerClass, "_UIMultiLayer") != 0) {
        WithoutLayerActions actions(calls);
        const bool darkMode = IsLayerDarkMode(calls, layer);
        using SetDouble = void (*)(void *, void *, double);
        if (const auto setR = reinterpret_cast<SetDouble>(calls.lookup(layer, "setCornerRadius:")))
            setR(layer, calls.selector("setCornerRadius:"), 26.0);
        if (calls.lookup(layer, "setMasksToBounds:"))
            calls.callObjects(layer, "setMasksToBounds:", reinterpret_cast<void *>(1));
        if (!InstallGpuGlassSentinel(calls, layer, 26.0, 0 /* Frosted Blur */,
                darkMode ? 0.14f : 0.96f, darkMode ? 0.14f : 0.96f, darkMode ? 0.16f : 0.98f,
                darkMode ? 0.78f : 0.84f, darkMode, 0u)) {
            const auto rel = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
            if (void *bg = CreateSRGBColor(darkMode ? 0.16f : 0.96f, darkMode ? 0.16f : 0.96f,
                    darkMode ? 0.18f : 0.98f, darkMode ? 0.94f : 0.96f)) {
                calls.callObjects(layer, "setBackgroundColor:", bg);
                if (rel) rel(bg);
            }
        }
    }

    // In iOS 26, UIKit's UIViewInProcessLayerAnimationCoordinator (AnimationKit)
    // drives fluid spring transitions (UITabBar lens, UIContextMenuListView
    // opacity, UINavigationController) via additive CAPresentationModifiers
    // updated by _UIUpdateScheduler. Without a backboardd DisplayLink ticking
    // _UIUpdateScheduler, those additive modifiers stay frozen at their initial
    // -delta forever (e.g. holding _UIContextMenuListView at opacity=0.00 even
    // though model opacity=1.00, and holding _UILiquidLensView at the old tab).
    // Clear stuck presentationModifiers so every layer renders its model state,
    // except active drag platters/previews driven by UIViewPropertyAnimator.
    const bool isDragPreviewDelegate = delegateClass && (
        std::strcmp(delegateClass, "_UIContentPlatterView") == 0 ||
        std::strstr(delegateClass, "DragPreview") != nullptr ||
        std::strstr(delegateClass, "PlatterView") != nullptr);
    if (!isDragPreviewDelegate && calls.lookup(layer, "presentationModifiers")) {
        if (void *mods = calls.callObject(layer, "presentationModifiers")) {
            const unsigned long mc = calls.callCount(mods, "count");
            if (mc > 0) {
                static std::atomic<unsigned> pmLogs {0};
                if (pmLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAnim",
                        "Cleared %{public}lu stuck presentationModifiers on %{public}s[%{public}s]",
                        mc, layerClass ? layerClass : "?", delegateClass ? delegateClass : "-");
                }
                WithoutLayerActions actions(calls);
                if (calls.lookup(layer, "setPresentationModifiers:")) {
                    calls.callObjects(layer, "setPresentationModifiers:", nullptr);
                } else if (calls.lookup(layer, "removePresentationModifier:")) {
                    for (unsigned long mi = mc; mi-- > 0;) {
                        if (void *m = calls.callObjects(mods, "objectAtIndexedSubscript:", reinterpret_cast<void *>(mi))) {
                            calls.callObjects(layer, "removePresentationModifier:", m);
                        }
                    }
                }
            }
        }
    }

    // CALayers with shadowOpacity > 0 trigger an offscreen shadow blur pass in
    // QuartzCore CARenderer whose framebuffer-fetch shader is unsupported on
    // Maleoon Vulkan and falls back to an unblurred sharp silhouette (painting
    // sharp square corner artifacts on rounded tiles and 1px bevels while adding
    // 100+ extra draw/pipeline calls per frame, e.g. SwiftUI .shadow() in 2048).
    using GetFloat = float (*)(void *, void *);
    using SetFloat = void (*)(void *, void *, float);
    void *const selShOp = calls.selector("shadowOpacity");
    const auto getShadowOp = reinterpret_cast<GetFloat>(calls.lookupClassSelector(layerObjCls, selShOp));
    if (getShadowOp && getShadowOp(layer, selShOp) > 0.0f) {
        if (const auto setShadowOp = reinterpret_cast<SetFloat>(calls.lookupClassSelector(layerObjCls, calls.selector("setShadowOpacity:")))) {
            WithoutLayerActions actions(calls);
            setShadowOp(layer, calls.selector("setShadowOpacity:"), 0.0f);
        }
    }
}

void AuditSwitchLayers(GuestSceneCalls &calls, void *root, uint64_t paint)
{
    unsigned visited = 0;
    const auto walk = [&](auto &self, void *layer, unsigned depth, bool inSwitch) -> void {
        if (!layer || depth > 14 || ++visited > 128) return;
        auto *delegate = calls.callObject(layer, "delegate");
        const char *name = delegate ? calls.getClassName(calls.getObjectClass(delegate)) : "nil";
        inSwitch |= name && !std::strcmp(name, "UISwitchModernVisualElement");
        if (inSwitch) {
            const auto record = [&](void *object, const char *kind) {
                using Rect = hm::graphics::CGRect;
                using GetRect = Rect (*)(void *, void *);
                using GetDouble = double (*)(void *, void *);
                const auto frame = reinterpret_cast<GetRect>(calls.lookup(object, "frame"));
                const auto radius = reinterpret_cast<GetDouble>(calls.lookup(object, "cornerRadius"));
                if (!frame || !radius) return;
                const auto f = frame(object, calls.selector("frame"));
                auto *mask = calls.callObject(object, "mask");
                auto *keys = calls.callObject(object, "animationKeys");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSwitch",
                    "guest=%{public}llu paint=%{public}llu depth=%{public}u layer=%{public}p kind=%{public}s class=%{public}s delegate=%{public}s frame=(%{public}.2f,%{public}.2f,%{public}.2f,%{public}.2f) radius=%{public}.2f clip=%{public}lu mask=%{public}p animations=%{public}lu",
                    (unsigned long long)CurrentSession().logicalPid, (unsigned long long)paint,
                    depth, layer, kind, calls.getClassName(calls.getObjectClass(object)), name ? name : "nil",
                    f.origin.x, f.origin.y, f.size.width, f.size.height,
                    radius(object, calls.selector("cornerRadius")), calls.callCount(object, "masksToBounds"),
                    mask, calls.callCount(keys, "count"));
            };
            record(layer, "model");
            if (auto *presentation = calls.callObject(layer, "presentationLayer"))
                record(presentation, "presentation");
        }
        auto *children = calls.callObject(layer, "sublayers");
        const auto count = calls.callCount(children, "count");
        for (unsigned long i = 0; i < count && visited < 128; ++i)
            self(self, calls.callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), depth + 1, inSwitch);
    };
    walk(walk, root, 0, false);
}

bool IsImageViewDelegate(GuestSceneCalls &calls, void *delegate)
{
    if (!delegate) return false;
    void *delegateObjClass = calls.getObjectClass(delegate);
    if (!delegateObjClass) return false;
    static thread_local void *imageViewClass = nullptr;
    if (!imageViewClass) imageViewClass = calls.getClass("UIImageView");
    if (!imageViewClass) return false;
    if (delegateObjClass == imageViewClass) return true;
    static thread_local std::unordered_map<void *, bool> kindCache;
    const auto it = kindCache.find(delegateObjClass);
    if (it != kindCache.end()) return it->second;
    using IsKindOfClass = bool (*)(void *, void *, void *);
    const auto imp = reinterpret_cast<IsKindOfClass>(calls.lookup(delegate, "isKindOfClass:"));
    const bool matches = imp && imp(delegate, calls.selector("isKindOfClass:"), imageViewClass);
    if (kindCache.size() < 256) kindCache.emplace(delegateObjClass, matches);
    return matches;
}

bool IsImageViewLayer(GuestSceneCalls &calls, void *layer)
{
    return IsImageViewDelegate(calls, calls.callObject(layer, "delegate"));
}

// A layer whose bitmap rows must be reflected before the offscreen renderer
// sees them. `contentsAreFlipped` is true for nearly every layer, so it cannot
// select the layers by itself: reflecting a track image that CoreAnimation
// already draws correctly turns it over. Exactly two producers ship a bitmap
// that arrives with the wrong row order:
//   * UIKit `UIImageView`, which the first fix targeted and the toggle thumb
//     still depends on;
//   * SwiftUI `SwiftUI.ImageLayer`, whose delegate is `_SwiftUILayerDelegate`
//     and which every `Label(systemImage:)` draws into.
// The symbol layer is what made SF Symbols come out mirrored while the text
// beside it, rasterised through `CGDrawingLayer`, stayed upright.
bool LayerNeedsImageOrientationCorrection(GuestSceneCalls &calls, void *layer,
    void *layerDelegate, const char *layerClass)
{
    const bool isSwiftUIImage = layerClass && std::strcmp(layerClass, "SwiftUI.ImageLayer") == 0;
    if (!isSwiftUIImage && !IsImageViewDelegate(calls, layerDelegate)) return false;
    return calls.callCount(layer, "contentsAreFlipped") != 0;
}

bool LayerNeedsImageOrientationCorrection(GuestSceneCalls &calls, void *layer)
{
    return LayerNeedsImageOrientationCorrection(
        calls, layer, calls.callObject(layer, "delegate"),
        calls.getClassName(calls.getObjectClass(layer)));
}
}

bool RememberPreparedGuestImage(GuestSceneCalls &calls, void *layer, void *image)
{
    if (!LayerNeedsImageOrientationCorrection(calls, layer)) return true;
    const auto set = reinterpret_cast<void (*)(void *, const void *, void *, uintptr_t)>(
        SceneGraphicsSymbol("objc_setAssociatedObject"));
    if (!set) return false;
    // The image has no reference back to its layer. The guest ObjC runtime
    // releases this one retained marker when replaced or when the layer dies.
    set(layer, &preparedImageKey, image, 1); // RETAIN_NONATOMIC
    return true;
}

bool PrepareGuestImageLayer(GuestSceneCalls &calls, void *layer,
    void *layerDelegate, const char *layerClass, void *&outContents, bool &hasContents)
{
    if (!LayerNeedsImageOrientationCorrection(calls, layer, layerDelegate, layerClass)) return true;
    void *contents = calls.callObject(layer, "contents");
    outContents = contents;
    hasContents = true;
    if (!contents) {
        const auto set = reinterpret_cast<void (*)(void *, const void *, void *, uintptr_t)>(
            SceneGraphicsSymbol("objc_setAssociatedObject"));
        if (!set) return false;
        set(layer, &preparedImageKey, nullptr, 1);
        return true;
    }
    const auto get = reinterpret_cast<void *(*)(void *, const void *)>(
        SceneGraphicsSymbol("objc_getAssociatedObject"));
    if (!get) return false;
    if (get(layer, &preparedImageKey) == contents) return true;
    const auto typeID = reinterpret_cast<uint64_t (*)(void *)>(SceneGraphicsSymbol("CFGetTypeID"));
    const auto imageTypeID = reinterpret_cast<uint64_t (*)()>(SceneGraphicsSymbol("CGImageGetTypeID"));
    if (!typeID || !imageTypeID) return false;
    if (typeID(contents) != imageTypeID()) return true;
    // UISwitch animates between original UIImageView contents. Normalizing
    // only the model bitmap leaves the original animation key frames flipped.
    if (IsImageViewDelegate(calls, layerDelegate)) {
        auto *parent = calls.callObject(layer, "superlayer");
        auto *container = calls.callObject(parent, "superlayer");
        auto *delegate = calls.callObject(container, "delegate");
        const auto *name = delegate ? calls.getClassName(calls.getObjectClass(delegate)) : nullptr;
        const auto setFlip = reinterpret_cast<void (*)(void *, void *, bool)>(
            calls.lookup(layer, "setContentsAreFlipped:"));
        if (name && std::strcmp(name, "UISwitchModernVisualElement") == 0 && setFlip) {
            WithoutLayerActions actions(calls);
            setFlip(layer, calls.selector("setContentsAreFlipped:"), false);
            return true;
        }
    }
    const auto retain = reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CFRetain"));
    const auto release = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
    const auto set = reinterpret_cast<void (*)(void *, const void *, void *, uintptr_t)>(
        SceneGraphicsSymbol("objc_setAssociatedObject"));
    if (!set) return false;

    // Cache flipped CGImages by source CGImage pointer (e.g. SF Symbols reused
    // across UICollectionView / SwiftUI List cell recycles during mid-list scroll).
    struct FlippedCacheEntry { void *src = nullptr; void *flipped = nullptr; uint64_t used = 0; };
    static thread_local std::array<FlippedCacheEntry, 32> flippedCache {};
    static thread_local uint64_t flippedCacheEpoch = 0;
    for (auto &entry : flippedCache) {
        if (entry.src == contents && entry.flipped) {
            entry.used = ++flippedCacheEpoch;
            set(layer, &preparedImageKey, entry.flipped, 1);
            WithoutLayerActions actions(calls);
            calls.callObjects(layer, "setContents:", entry.flipped);
            outContents = entry.flipped;
            return true;
        }
    }

    const auto widthFn = reinterpret_cast<size_t (*)(void *)>(SceneGraphicsSymbol("CGImageGetWidth"));
    const auto heightFn = reinterpret_cast<size_t (*)(void *)>(SceneGraphicsSymbol("CGImageGetHeight"));
    const auto bitsFn = reinterpret_cast<size_t (*)(void *)>(SceneGraphicsSymbol("CGImageGetBitsPerComponent"));
    const auto alphaFn = reinterpret_cast<uint32_t (*)(void *)>(SceneGraphicsSymbol("CGImageGetAlphaInfo"));
    if (!widthFn || !heightFn || !bitsFn) return false;
    // The current UI render target is eight bits per component. Leave HDR
    // image formats outside this compatibility path rather than truncate them.
    if (bitsFn(contents) != 8) return true;
    const size_t width = widthFn(contents), height = heightFn(contents);
    constexpr size_t maxPixels = 64 * 1024 * 1024 / 4;
    if (!width || !height || width > maxPixels || height > maxPixels / width) return false;
    const uint32_t alphaInfo = alphaFn ? alphaFn(contents) : 0;
    const bool alphaOnly = (alphaInfo == 7 /* kCGImageAlphaOnly */);
    const auto colorSpace = reinterpret_cast<void *(*)()>(SceneGraphicsSymbol("CGColorSpaceCreateDeviceRGB"));
    const auto create = reinterpret_cast<void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t)>(SceneGraphicsSymbol("CGBitmapContextCreate"));
    const auto draw = reinterpret_cast<void (*)(void *, hm::graphics::CGRect, void *)>(SceneGraphicsSymbol("CGContextDrawImage"));
    const auto translate = reinterpret_cast<void (*)(void *, double, double)>(SceneGraphicsSymbol("CGContextTranslateCTM"));
    const auto scale = reinterpret_cast<void (*)(void *, double, double)>(SceneGraphicsSymbol("CGContextScaleCTM"));
    const auto makeImage = reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CGBitmapContextCreateImage"));
    if (!colorSpace || !create || !draw || !translate || !scale || !makeImage || !release) return false;
    void *context = nullptr;
    if (alphaOnly) {
        // Preserve 1-channel kCGImageAlphaOnly template masks! Drawing an
        // alpha-only CGImage into a DeviceRGB RGBA bitmap context fills RGB
        // with (0,0,0), turning tinted toolbar/back-chevron template icons black.
        context = create(nullptr, width, height, 8, width, nullptr, 7 /* kCGImageAlphaOnly */);
    } else {
        void *cs = colorSpace();
        context = cs ? create(nullptr, width, height, 8, width * 4, cs, 0x2002) : nullptr;
        if (cs) release(cs);
    }
    if (!context) return false;
    // Reflect image rows only. Model geometry, cap insets, contentsRect,
    // contentsCenter and the UIKit-owned flip flags remain untouched.
    translate(context, 0, double(height));
    scale(context, 1, -1);
    draw(context, {{0, 0}, {double(width), double(height)}}, contents);
    void *image = makeImage(context);
    release(context);
    if (!image) return false;
    set(layer, &preparedImageKey, image, 1);
    WithoutLayerActions actions(calls);
    calls.callObjects(layer, "setContents:", image);
    outContents = image;
    if (retain) {
        auto *victim = &flippedCache[0];
        for (auto &entry : flippedCache) {
            if (!entry.src) { victim = &entry; break; }
            if (entry.used < victim->used) victim = &entry;
        }
        if (victim->src) release(victim->src);
        if (victim->flipped) release(victim->flipped);
        victim->src = retain(contents);
        victim->flipped = retain(image);
        victim->used = ++flippedCacheEpoch;
    }
    const auto n = CurrentSession().renderer->imageOrientationConversions.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n <= 16) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Prepared image orientation guest=%{public}llu count=%{public}llu pixels=%{public}zux%{public}zu alpha=%{public}u layer=%{public}s",
        (unsigned long long)CurrentSession().logicalPid, (unsigned long long)n, width, height, alphaInfo,
        layerClass ? layerClass : "unknown");
    release(image);
    return true;
}

bool PrepareGuestImageLayer(GuestSceneCalls &calls, void *layer)
{
    void *contents = nullptr;
    bool hasContents = false;
    return PrepareGuestImageLayer(
        calls, layer, calls.callObject(layer, "delegate"),
        calls.getClassName(calls.getObjectClass(layer)), contents, hasContents);
}

namespace {
// The offscreen renderer cannot import the root's drawing backing store.
// Keep the opaque background that belongs to that root in the layer tree.
bool RefreshOpaqueRootBackground(GuestSceneCalls &calls, void *root)
{
    static const char backgroundKey = 0;
    const auto get = reinterpret_cast<void *(*)(void *, const void *)>(SceneGraphicsSymbol("objc_getAssociatedObject"));
    const auto set = reinterpret_cast<void (*)(void *, const void *, void *, uintptr_t)>(
        SceneGraphicsSymbol("objc_setAssociatedObject"));
    const auto alpha = reinterpret_cast<double (*)(void *)>(SceneGraphicsSymbol("CGColorGetAlpha"));
    if (!get || !set || !alpha) return false;
    void *fill = get(root, &backgroundKey);
    void *background = calls.callObject(root, "backgroundColor");
    if (!background || alpha(background) != 1) {
        if (fill) {
            WithoutLayerActions actions(calls);
            calls.callObject(fill, "removeFromSuperlayer");
            set(root, &backgroundKey, nullptr, 1);
            return true;
        }
        return false;
    }
    if (fill && calls.callObject(fill, "backgroundColor") == background) return false;
    WithoutLayerActions actions(calls);
    if (!fill) {
        void *contents = calls.callObject(root, "contents");
        const auto type = reinterpret_cast<uint64_t (*)(void *)>(SceneGraphicsSymbol("CFGetTypeID"));
        const auto describe = reinterpret_cast<void *(*)(uint64_t)>(SceneGraphicsSymbol("CFCopyTypeIDDescription"));
        const auto release = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
        if (!contents || !type || !describe || !release) return false;
        void *description = describe(type(contents));
        const auto *name = description ? static_cast<const char *>(calls.callObject(description, "UTF8String")) : nullptr;
        const bool backingStore = name && std::strcmp(name, "CABackingStore") == 0;
        if (description) release(description);
        if (!backingStore) return false;
        fill = calls.callObject(calls.getClass("CALayer"), "layer");
        const auto bounds = reinterpret_cast<CGRect (*)(void *, void *)>(calls.lookup(root, "bounds"));
        const auto setFrame = reinterpret_cast<void (*)(void *, void *, CGRect)>(calls.lookup(fill, "setFrame:"));
        const auto resize = reinterpret_cast<void (*)(void *, void *, unsigned)>(calls.lookup(fill, "setAutoresizingMask:"));
        if (!bounds || !setFrame || !resize || !calls.lookup(root, "insertSublayer:atIndex:")) return false;
        setFrame(fill, calls.selector("setFrame:"), bounds(root, calls.selector("bounds")));
        constexpr unsigned widthAndHeightSizable = 2 | 16;
        resize(fill, calls.selector("setAutoresizingMask:"), widthAndHeightSizable);
        calls.callObjects(root, "insertSublayer:atIndex:", fill, nullptr);
        set(root, &backgroundKey, fill, 1);
    }
    calls.callObjects(fill, "setBackgroundColor:", background);
    return true;
}

// Animate the original switch atlas in its clip layer. The Metal bridge
// supports alpha in CGImages even when it cannot render a rounded group mask.
bool RefreshSwitchTrack(GuestSceneCalls &calls, void *clipLayer, const CGRect &bounds, double scale,
    uint64_t generation)
{
    static const char atlasKey = 0;
    static const char atlasImageKey = 0;
    const auto get = reinterpret_cast<void *(*)(void *, const void *)>(SceneGraphicsSymbol("objc_getAssociatedObject"));
    const auto set = reinterpret_cast<void (*)(void *, const void *, void *, uintptr_t)>(
        SceneGraphicsSymbol("objc_setAssociatedObject"));
    const auto getRect = [&](void *layer, const char *selector) {
        const auto imp = reinterpret_cast<CGRect (*)(void *, void *)>(calls.lookup(layer, selector));
        return imp ? imp(layer, calls.selector(selector)) : CGRect{};
    };
    if (!get || !set) return false;
    auto &frames = CurrentSession().renderer->roundedTrackFrames;
    auto *sprite = get(clipLayer, &atlasKey);
    const bool replacing = sprite != nullptr;
    void *installed = calls.callObject(clipLayer, "contents");
    if (!sprite) {
        if (!calls.callCount(clipLayer, "masksToBounds") || calls.callObject(clipLayer, "mask") ||
                installed) return false;
        const auto children = calls.callObject(clipLayer, "sublayers");
        const auto count = calls.callCount(children, "count");
        for (unsigned long i = 0; i < count; ++i) {
            auto *child = calls.callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
            const auto frame = getRect(child, "frame");
            if (frame.size.width > bounds.size.width && frame.size.height == bounds.size.height &&
                    IsImageViewLayer(calls, child)) {
                sprite = child;
                break;
            }
        }
        if (!sprite) return false;
        const auto opacity = reinterpret_cast<float (*)(void *, void *)>(calls.lookup(sprite, "opacity"));
        if (!opacity || opacity(sprite, calls.selector("opacity")) != 1.0f) return false;
    }
    const auto opacity = reinterpret_cast<void (*)(void *, void *, float)>(calls.lookup(sprite, "setOpacity:"));
    if (!opacity) return false;
    auto cached = frames.find(clipLayer);
    const auto stopReplacing = [&] {
        if (!replacing) return false;
        WithoutLayerActions actions(calls);
        if (installed && installed == get(clipLayer, &atlasImageKey))
            calls.callObjects(clipLayer, "setContents:", nullptr);
        set(clipLayer, &atlasImageKey, nullptr, 1);
        opacity(sprite, calls.selector("setOpacity:"), 1);
        set(clipLayer, &atlasKey, nullptr, 1);
        frames.erase(clipLayer);
        return true;
    };
    if (calls.callCount(sprite, "isHidden") || !calls.callCount(clipLayer, "masksToBounds") ||
            calls.callObject(sprite, "superlayer") != clipLayer || calls.callObject(clipLayer, "mask") ||
            !(scale > 0 && scale <= 8) || !(bounds.size.width > 0 && bounds.size.width <= 256) ||
            !(bounds.size.height > 0 && bounds.size.height <= 256)) {
        return stopReplacing();
    }
    const auto getRadius = reinterpret_cast<double (*)(void *, void *)>(calls.lookup(clipLayer, "cornerRadius"));
    const double radius = getRadius ? getRadius(clipLayer, calls.selector("cornerRadius")) : 0;
    const auto type = reinterpret_cast<uint64_t (*)(void *)>(SceneGraphicsSymbol("CFGetTypeID"));
    const auto imageType = reinterpret_cast<uint64_t (*)()>(SceneGraphicsSymbol("CGImageGetTypeID"));
    auto *presentation = calls.callObject(sprite, "presentationLayer");
    const auto frame = getRect(presentation ? presentation : sprite, "frame");
    auto *atlas = calls.callObject(sprite, "contents");
    if (!(radius > 0) || !std::isfinite(radius) || !std::isfinite(frame.origin.x) ||
            !std::isfinite(frame.origin.y) || !atlas || !type || !imageType || type(atlas) != imageType() ||
            !(frame.size.width > bounds.size.width) || frame.size.height != bounds.size.height) {
        return stopReplacing();
    }
    if (cached != frames.end()) {
        auto &last = cached->second;
        last.generation = generation;
        const auto equalRects = [](const CGRect &a, const CGRect &b) {
            return a.origin.x == b.origin.x && a.origin.y == b.origin.y &&
                a.size.width == b.size.width && a.size.height == b.size.height;
        };
        if (last.installed == installed && last.source == atlas && last.scale == scale && last.radius == radius &&
                equalRects(last.bounds, bounds) && equalRects(last.spriteFrame, frame)) return false;
    }
    const auto cs = reinterpret_cast<void *(*)()>(SceneGraphicsSymbol("CGColorSpaceCreateDeviceRGB"));
    const auto create = reinterpret_cast<void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t)>(
        SceneGraphicsSymbol("CGBitmapContextCreate"));
    const auto snapshot = reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CGBitmapContextCreateImage"));
    const auto draw = reinterpret_cast<void (*)(void *, CGRect, void *)>(SceneGraphicsSymbol("CGContextDrawImage"));
    const auto addPath = reinterpret_cast<void (*)(void *, void *)>(SceneGraphicsSymbol("CGContextAddPath"));
    const auto path = reinterpret_cast<void *(*)(CGRect, double, double, void *)>(SceneGraphicsSymbol("CGPathCreateWithRoundedRect"));
    const auto clip = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CGContextClip"));
    const auto release = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
    if (!cs || !create || !snapshot || !draw || !addPath || !path || !clip || !release) {
        return stopReplacing();
    }
    const size_t width = std::ceil(bounds.size.width * scale);
    const size_t height = std::ceil(bounds.size.height * scale);
    const CGRect rect {{0, 0}, {double(width), double(height)}};
    const double scaleX = width / bounds.size.width, scaleY = height / bounds.size.height;
    auto *colorSpace = cs();
    void *context = colorSpace ? create(nullptr, width, height, 8, width * 4, colorSpace, 0x2002) : nullptr;
    if (colorSpace) release(colorSpace);
    if (!context) {
        return stopReplacing();
    }
    void *image = nullptr;
    if (void *shape = path(rect, radius * scaleX, radius * scaleY, nullptr)) {
        addPath(context, shape);
        clip(context);
        release(shape);
        const CGRect imageRect {{(frame.origin.x - bounds.origin.x) * scaleX,
            (bounds.origin.y + bounds.size.height - frame.origin.y - frame.size.height) * scaleY},
            {frame.size.width * scaleX, frame.size.height * scaleY}};
        draw(context, imageRect, atlas);
        image = snapshot(context);
    }
    release(context);
    if (!image) {
        return stopReplacing();
    }
    WithoutLayerActions actions(calls);
    if (!replacing) {
        opacity(sprite, calls.selector("setOpacity:"), 0);
        set(clipLayer, &atlasKey, sprite, 1);
    }
    calls.callObjects(clipLayer, "setContents:", image);
    set(clipLayer, &atlasImageKey, image, 1);
    frames[clipLayer] = {atlas, image, bounds, frame, scale, radius, generation};
    release(image);
    return true;
}

bool RasterizeBackingStore(GuestSceneCalls &calls, void *layer, bool &didRasterize,
    void *prefetchedContents = nullptr, bool hasPrefetchedContents = false)
{
    auto &raster = CurrentSession().renderer->backingRaster;
    if (!raster.attempted) {
        raster.attempted = true;
        using Dlsym = void *(*)(void *, const char *);
        const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
        if (!dlsym) return false;
        const auto symbol = [&](const char *name) { return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name); };
        raster.typeID = reinterpret_cast<decltype(raster.typeID)>(symbol("CFGetTypeID"));
        raster.describeType = reinterpret_cast<decltype(raster.describeType)>(symbol("CFCopyTypeIDDescription"));
        raster.release = reinterpret_cast<decltype(raster.release)>(symbol("CFRelease"));
        raster.createColorSpace = reinterpret_cast<decltype(raster.createColorSpace)>(symbol("CGColorSpaceCreateDeviceRGB"));
        raster.createContext = reinterpret_cast<decltype(raster.createContext)>(symbol("CGBitmapContextCreate"));
        raster.createImage = reinterpret_cast<decltype(raster.createImage)>(symbol("CGBitmapContextCreateImage"));
        raster.data = reinterpret_cast<decltype(raster.data)>(symbol("CGBitmapContextGetData"));
        raster.save = reinterpret_cast<decltype(raster.save)>(symbol("CGContextSaveGState"));
        raster.restore = reinterpret_cast<decltype(raster.restore)>(symbol("CGContextRestoreGState"));
        raster.clear = reinterpret_cast<decltype(raster.clear)>(symbol("CGContextClearRect"));
        raster.scale = reinterpret_cast<decltype(raster.scale)>(symbol("CGContextScaleCTM"));
        raster.translate = reinterpret_cast<decltype(raster.translate)>(symbol("CGContextTranslateCTM"));
        raster.ready = raster.typeID && raster.describeType && raster.release && raster.createColorSpace &&
            raster.createContext && raster.createImage && raster.save && raster.restore && raster.clear &&
            raster.scale && raster.translate;
    }
    if (!raster.ready) return false;
    void *contents = hasPrefetchedContents ? prefetchedContents : calls.callObject(layer, "contents");
    if (!contents) return true;
    GuestColorMatrix pendingMat {};
    uint64_t pendingMatHash = 0;
    bool pendingMatUnapplied = false;
    const bool hasPendingMat = ReadPendingColorMatrix(calls, layer, pendingMat, pendingMatHash, pendingMatUnapplied);

    const uint64_t type = raster.typeID(contents);
    static thread_local uint64_t cgImageType = 0;
    if (!cgImageType) {
        if (const auto imgTypeFn = reinterpret_cast<uint64_t (*)()>(SceneGraphicsSymbol("CGImageGetTypeID"))) {
            cgImageType = imgTypeFn();
        }
    }
    const bool isCGImage = (cgImageType && type == cgImageType);
    if (isCGImage) {
        if (!hasPendingMat || !pendingMatUnapplied) return true;
        // Apply pending vibrantColorMatrix once to an already-rasterized CGImage
        // without changing its row orientation.
        const auto widthFn = reinterpret_cast<size_t (*)(void *)>(SceneGraphicsSymbol("CGImageGetWidth"));
        const auto heightFn = reinterpret_cast<size_t (*)(void *)>(SceneGraphicsSymbol("CGImageGetHeight"));
        const auto drawFn = reinterpret_cast<void (*)(void *, hm::graphics::CGRect, void *)>(SceneGraphicsSymbol("CGContextDrawImage"));
        if (!widthFn || !heightFn || !drawFn) return true;
        const size_t width = widthFn(contents), height = heightFn(contents);
        constexpr size_t maxPixels = 64 * 1024 * 1024 / 4;
        if (!width || !height || width > maxPixels || height > maxPixels / width) return true;
        auto *target = &raster.targets[0];
        for (auto &candidate : raster.targets) {
            if (candidate.context && candidate.width == width && candidate.height == height) {
                target = &candidate; break;
            }
            if (candidate.used < target->used) target = &candidate;
        }
        if (!target->context || target->width != width || target->height != height) {
            if (target->context) raster.release(target->context);
            target->context = nullptr;
            if (!raster.colorSpace) raster.colorSpace = raster.createColorSpace();
            if (!raster.colorSpace) return false;
            target->context = raster.createContext(nullptr, width, height, 8, width * 4, raster.colorSpace, 0x2002);
            if (!target->context) return false;
            target->width = width; target->height = height;
            raster.contextCreates.fetch_add(1, std::memory_order_relaxed);
        }
        target->used = ++raster.epoch;
        raster.clear(target->context, {{0, 0}, {double(width), double(height)}});
        drawFn(target->context, {{0, 0}, {double(width), double(height)}}, contents);
        if (void *pixels = raster.data ? raster.data(target->context) : nullptr) {
            ApplyMatrixToPixelsBGRA(static_cast<uint8_t *>(pixels), width, height, pendingMat);
        }
        void *image = raster.createImage(target->context);
        if (!image) return false;
        {
            WithoutLayerActions actions(calls);
            calls.callObjects(layer, "setContents:", image);
        }
        if (void *hd = MakeNSDataCopy(calls, &pendingMatHash, sizeof(pendingMatHash)))
            SetAssociatedObj(layer, &kAppliedColorMatrixHashKey, hd, 1);
        const bool prepared = RememberPreparedGuestImage(calls, layer, image);
        raster.release(image);
        didRasterize = true;
        raster.conversions.fetch_add(1, std::memory_order_relaxed);
        return prepared;
    }
    if (!raster.backingStoreType) {
        void *description = raster.describeType(type);
        const char *name = description ? reinterpret_cast<const char *>(calls.callObject(description, "UTF8String")) : nullptr;
        if (name && !std::strcmp(name, "CABackingStore")) raster.backingStoreType = type;
        if (description) raster.release(description);
    }
    bool tinted = false;
    if (!raster.backingStoreType || type != raster.backingStoreType) {
        static thread_local void *tintedImageClass = nullptr;
        static thread_local bool tintedClassLookedUp = false;
        if (!tintedClassLookedUp) {
            tintedImageClass = calls.getClass("CATintedImage");
            tintedClassLookedUp = true;
        }
        void *contentsObjClass = calls.getObjectClass(contents);
        if (tintedImageClass) {
            tinted = (contentsObjClass == tintedImageClass);
        } else {
            const char *contentsClass = calls.getClassName(contentsObjClass);
            tinted = contentsClass && !std::strcmp(contentsClass, "CATintedImage");
        }
        if (!tinted && !(hasPendingMat && pendingMatUnapplied)) return true;
    }
    using Rect = hm::graphics::CGRect;
    using GetRect = Rect (*)(void *, void *);
    using GetScale = double (*)(void *, void *);
    const auto boundsMethod = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
    const auto scaleMethod = reinterpret_cast<GetScale>(calls.lookup(layer, "contentsScale"));
    if (!boundsMethod || !scaleMethod || !calls.lookup(layer, "renderInContext:")) return false;
    // A prepared CGImage has already left the backing-store path above.
    // UIKit can reinstall or recycle the store when a view returns to the
    // hierarchy. The current store needs conversion even at a seen address.
    const Rect bounds = boundsMethod(layer, calls.selector("bounds"));
    const double scale = scaleMethod(layer, calls.selector("contentsScale"));
    if (std::isfinite(bounds.size.width) && std::isfinite(bounds.size.height) &&
            (bounds.size.width <= 0.0 || bounds.size.height <= 0.0)) {
        // Zero-area leaf layers (e.g. hidden scroll indicators or empty labels)
        // have no pixels to rasterize; skipping them must not abort the frame.
        return true;
    }
    const double pw = std::ceil(bounds.size.width * scale), ph = std::ceil(bounds.size.height * scale);
    constexpr double maxBytes = 64.0 * 1024 * 1024;
    if (!std::isfinite(pw) || !std::isfinite(ph) || !std::isfinite(scale) || scale <= 0 ||
            pw <= 0 || ph <= 0 || pw > maxBytes / 4 || ph > maxBytes / 4 || pw * ph > maxBytes / 4) {
        static std::atomic<unsigned> rasterFailLogs {0};
        if (rasterFailLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            const char *cls = calls.getClassName(calls.getObjectClass(layer));
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                "RasterizeBackingStore rejected layer=%{public}s bounds=(%{public}.1f,%{public}.1f) scale=%{public}.2f",
                cls ? cls : "unknown", bounds.size.width, bounds.size.height, scale);
        }
        return false;
    }
    const size_t width = static_cast<size_t>(pw), height = static_cast<size_t>(ph);
    auto *target = &raster.targets[0];
    for (auto &candidate : raster.targets) {
        if (candidate.context && candidate.width == width && candidate.height == height) {
            target = &candidate; break;
        }
        if (candidate.used < target->used) target = &candidate;
    }
    if (!target->context || target->width != width || target->height != height) {
        if (target->context) raster.release(target->context);
        target->context = nullptr;
        if (!raster.colorSpace) raster.colorSpace = raster.createColorSpace();
        // CoreGraphics owns the bitmap storage. A CGImage snapshot must never
        // reference a temporary host vector that expires after this call.
        if (!raster.colorSpace) return false;
        target->context = raster.createContext(nullptr, width, height, 8, width * 4, raster.colorSpace, 0x2002);
        if (!target->context) return false;
        target->width = width; target->height = height;
        raster.contextCreates.fetch_add(1, std::memory_order_relaxed);
    }
    target->used = ++raster.epoch;
    raster.clear(target->context, {{0, 0}, {double(width), double(height)}});
    raster.save(target->context);
    raster.scale(target->context, scale, scale);
    raster.translate(target->context, -bounds.origin.x, -bounds.origin.y);
    calls.callObjects(layer, "renderInContext:", target->context);
    raster.restore(target->context);
    void *pixels = raster.data ? raster.data(target->context) : nullptr;
    if (hasPendingMat && pixels) {
        ApplyMatrixToPixelsBGRA(static_cast<uint8_t *>(pixels), width, height, pendingMat);
        if (void *hd = MakeNSDataCopy(calls, &pendingMatHash, sizeof(pendingMatHash)))
            SetAssociatedObj(layer, &kAppliedColorMatrixHashKey, hd, 1);
    }

    // renderInContext: draws into the bottom-left CGBitmapContext in layer
    // coordinates, producing rows that already match UIKit/SwiftUI's
    // contentsAreFlipped=YES convention. Install the CGImage snapshot with
    // actions disabled so CoreAnimation never cross-fades the backing store.
    void *image = raster.createImage(target->context);
    if (!image) return false;
    {
        WithoutLayerActions actions(calls);
        calls.callObjects(layer, "setContents:", image);
    }
    const bool prepared = RememberPreparedGuestImage(calls, layer, image);
    raster.release(image); // CALayer owns the snapshot; context stays reusable.
    didRasterize = true;
    raster.conversions.fetch_add(1, std::memory_order_relaxed);
    return prepared;
}

// Local CARenderer/Vulkan lacks GPU CAShapeLayer fill shaders and falls back to
// hollow/dithered strokes on SwiftUI.ColorShapeLayer (e.g. SF Symbols like +/-,
// %, +, -, x, /, =). Rasterize leaf CAShapeLayers once into crisp CGImage
// contents via CoreGraphics renderInContext:, then clear fillColor/strokeColor
// so CARenderer draws only the hardware-accelerated CGImage quad at 60 FPS.
bool RasterizeShapeLayer(GuestSceneCalls &calls, void *layer, bool &didRasterize)
{
    if (!layer || !calls.lookup(layer, "path")) return true;
    void *path = calls.callObject(layer, "path");
    if (!path) return true;
    void *curFill = calls.lookup(layer, "fillColor") ? calls.callObject(layer, "fillColor") : nullptr;
    void *curStroke = calls.lookup(layer, "strokeColor") ? calls.callObject(layer, "strokeColor") : nullptr;
    void *prevImg = GetAssociatedObj(layer, &kShapeRasterImageKey);
    void *prevPath = GetAssociatedObj(layer, &kShapeRasterPathKey);
    void *curContents = calls.callObject(layer, "contents");

    if (!curFill && !curStroke) {
        if (prevImg && curContents == prevImg && prevPath == path) return true;
        if (!prevImg) return true;
        curFill = GetAssociatedObj(layer, &kShapeRasterFillKey);
        curStroke = GetAssociatedObj(layer, &kShapeRasterStrokeKey);
        if (!curFill && !curStroke) return true;
    }

    auto &raster = CurrentSession().renderer->backingRaster;
    if (!raster.attempted) {
        raster.attempted = true;
        using Dlsym = void *(*)(void *, const char *);
        const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
        if (!dlsym) return true;
        const auto symbol = [&](const char *name) { return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name); };
        raster.typeID = reinterpret_cast<decltype(raster.typeID)>(symbol("CFGetTypeID"));
        raster.describeType = reinterpret_cast<decltype(raster.describeType)>(symbol("CFCopyTypeIDDescription"));
        raster.release = reinterpret_cast<decltype(raster.release)>(symbol("CFRelease"));
        raster.createColorSpace = reinterpret_cast<decltype(raster.createColorSpace)>(symbol("CGColorSpaceCreateDeviceRGB"));
        raster.createContext = reinterpret_cast<decltype(raster.createContext)>(symbol("CGBitmapContextCreate"));
        raster.createImage = reinterpret_cast<decltype(raster.createImage)>(symbol("CGBitmapContextCreateImage"));
        raster.data = reinterpret_cast<decltype(raster.data)>(symbol("CGBitmapContextGetData"));
        raster.save = reinterpret_cast<decltype(raster.save)>(symbol("CGContextSaveGState"));
        raster.restore = reinterpret_cast<decltype(raster.restore)>(symbol("CGContextRestoreGState"));
        raster.clear = reinterpret_cast<decltype(raster.clear)>(symbol("CGContextClearRect"));
        raster.scale = reinterpret_cast<decltype(raster.scale)>(symbol("CGContextScaleCTM"));
        raster.translate = reinterpret_cast<decltype(raster.translate)>(symbol("CGContextTranslateCTM"));
        raster.ready = raster.typeID && raster.describeType && raster.release && raster.createColorSpace &&
            raster.createContext && raster.createImage && raster.save && raster.restore && raster.clear &&
            raster.scale && raster.translate;
    }
    if (!raster.ready || !calls.lookup(layer, "renderInContext:")) return true;

    using Rect = hm::graphics::CGRect;
    using GetRect = Rect (*)(void *, void *);
    using GetScale = double (*)(void *, void *);
    const auto boundsMethod = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
    const auto scaleMethod = reinterpret_cast<GetScale>(calls.lookup(layer, "contentsScale"));
    if (!boundsMethod || !scaleMethod) return true;
    const Rect bounds = boundsMethod(layer, calls.selector("bounds"));
    double scale = scaleMethod(layer, calls.selector("contentsScale"));
    if (!std::isfinite(scale) || scale <= 0.0) scale = 2.0;
    if (!std::isfinite(bounds.size.width) || !std::isfinite(bounds.size.height) ||
            bounds.size.width <= 0.0 || bounds.size.height <= 0.0) return true;
    const double pw = std::ceil(bounds.size.width * scale);
    const double ph = std::ceil(bounds.size.height * scale);
    if (!std::isfinite(pw) || !std::isfinite(ph) || pw <= 0 || ph <= 0 || pw > 2048 || ph > 2048) return true;

    const size_t width = static_cast<size_t>(pw), height = static_cast<size_t>(ph);
    auto *target = &raster.targets[0];
    for (auto &candidate : raster.targets) {
        if (candidate.context && candidate.width == width && candidate.height == height) {
            target = &candidate; break;
        }
        if (candidate.used < target->used) target = &candidate;
    }
    if (!target->context || target->width != width || target->height != height) {
        if (target->context) raster.release(target->context);
        target->context = nullptr;
        if (!raster.colorSpace) raster.colorSpace = raster.createColorSpace();
        if (!raster.colorSpace) return true;
        target->context = raster.createContext(nullptr, width, height, 8, width * 4, raster.colorSpace, 0x2002);
        if (!target->context) return true;
        target->width = width; target->height = height;
        raster.contextCreates.fetch_add(1, std::memory_order_relaxed);
    }
    target->used = ++raster.epoch;

    SetAssociatedObj(layer, &kShapeRasterPathKey, path, 1);
    SetAssociatedObj(layer, &kShapeRasterFillKey, curFill, 1);
    SetAssociatedObj(layer, &kShapeRasterStrokeKey, curStroke, 1);
    {
        WithoutLayerActions actions(calls);
        if (curContents && curContents == prevImg) calls.callObjects(layer, "setContents:", nullptr);
        if (curFill && calls.callObject(layer, "fillColor") != curFill) calls.callObjects(layer, "setFillColor:", curFill);
        if (curStroke && calls.callObject(layer, "strokeColor") != curStroke) calls.callObjects(layer, "setStrokeColor:", curStroke);
    }
    raster.clear(target->context, {{0, 0}, {double(width), double(height)}});
    raster.save(target->context);
    raster.scale(target->context, scale, scale);
    raster.translate(target->context, -bounds.origin.x, -bounds.origin.y);
    calls.callObjects(layer, "renderInContext:", target->context);
    raster.restore(target->context);
    void *image = raster.createImage(target->context);
    if (!image) return true;
    {
        WithoutLayerActions actions(calls);
        calls.callObjects(layer, "setContents:", image);
        if (calls.lookup(layer, "setFillColor:")) calls.callObjects(layer, "setFillColor:", nullptr);
        if (calls.lookup(layer, "setStrokeColor:")) calls.callObjects(layer, "setStrokeColor:", nullptr);
    }
    SetAssociatedObj(layer, &kShapeRasterImageKey, image, 1);
    raster.release(image);
    didRasterize = true;
    raster.conversions.fetch_add(1, std::memory_order_relaxed);
    return true;
}
} // namespace

namespace {

static void LogPresentedFrame(GuestSessionState &session);

static void LogPresentedFrame(GuestSessionState &session)
{
    char buffer[1400] {};
    const auto frame = hm_frame_diagnostics_for_session(session.logicalPid, 1);
    std::snprintf(buffer, sizeof(buffer),
        "Continuous frame guest=%llu timerReceives=%llu paints=%llu tls=%llu signals=%llu frames=%s",
        (unsigned long long)session.logicalPid,
        (unsigned long long)hm_process_timer_delivery_count(session.g_activeProcess),
        (unsigned long long)session.scenePaints.load(std::memory_order_relaxed),
        (unsigned long long)session.tlsFastTraps.load(std::memory_order_relaxed),
        (unsigned long long)session.signalCount.load(std::memory_order_relaxed),
        frame.c_str());
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "%{public}s", buffer);
}

// The pixel-sampled frame record keeps only a fraction of the frames, so a
// transition's frame rate cannot be derived from it. The timeline holds
// every presented frame, and the line reports the newest entries so a
// reader can compute the intervals of the transition that just happened.
static void LogFrameTimeline(GuestSessionState &session)
{
    constexpr size_t kEntries = 32;
    HmFrameTimelineEntry entries[kEntries] {};
    const auto count = hm_frame_diagnostics_timeline(session.logicalPid, entries, kEntries);
    if (!count) return;
    char buffer[1400] {};
    size_t used = std::snprintf(buffer, sizeof(buffer), "Frame timeline guest=%llu frames=%zu",
        (unsigned long long)session.logicalPid, count);
    for (size_t index = 0; index < count && used + 48 < sizeof(buffer); ++index) {
        used += std::snprintf(buffer + used, sizeof(buffer) - used, " %llu:%llu",
            (unsigned long long)entries[index].sequenceNumber,
            (unsigned long long)entries[index].timestampNs);
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "%{public}s", buffer);
}


static bool VulkanSwapchainEnabled()
{
    static const bool enabled = [] {
        if (const char *flag = std::getenv("HM_CA_VK_SWAPCHAIN"); flag && flag[0])
            return flag[0] != '0';
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-vk-swapchain", "r");
        if (!file) return true;
        int value = 1;
        const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file);
        return parsed ? value != 0 : true;
    }();
    return enabled;
}

static bool DirectBufferBlitEnabled()
{
    static const bool enabled = [] {
        if (const char *flag = std::getenv("HM_CA_DIRECT_BUFFER_BLIT"))
            return flag[0] != '0';
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-direct-buffer-blit", "r");
        if (!file) return false;
        int value = 0;
        const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file);
        return parsed ? value != 0 : false;
    }();
    return enabled;
}

static void RecycleReadbackBuffer(GuestSessionState::PresentSlot &slot, uint64_t buffer,
    uint32_t width, uint32_t height, uint32_t stride)
{
    if (!buffer) return;
    bool keep = false;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        if (!slot.stop && slot.poolWidth == width && slot.poolHeight == height &&
                slot.poolStride == stride && slot.freeReadbackBuffers.size() < 3) {
            slot.freeReadbackBuffers.push_back(buffer);
            keep = true;
        } else if (slot.poolAllocated > 0) {
            --slot.poolAllocated;
        }
    }
    if (!keep) hm_metal_objc_buffer_release(buffer);
    slot.spaceReady.notify_one();
}

// Presenter thread: copies the handed-over frame into the HarmonyOS
// graphic buffer and flushes it. Runs without the guest execution gate
// (pure host-side work), so a stalled compositor never blocks the guest
// main thread.
void *PresentWorkerMain(void *argument)
{
    auto *session = static_cast<GuestSessionState *>(argument);
    GuestSessionScope scope(*session);
    auto &slot = session->presentSlot;
    std::vector<uint8_t> frame;
    for (;;) {
        uint32_t width = 0, height = 0;
        void *texture = nullptr;
        uint64_t commandBuffer = 0;
        void *renderLayer = nullptr;
        double logicalWidth = 0, logicalHeight = 0;
        bool renderJob = false;
        GuestSessionState::PresentSlot::PendingBufferFrame bufferFrame {};
        bool hasBufferFrame = false;
        {
            std::unique_lock<std::mutex> lock(slot.mutex);
            slot.ready.wait(lock, [&] { return slot.pending || !slot.bufferQueue.empty() || slot.stop; });
            if (slot.stop && slot.bufferQueue.empty() && !slot.pending) break;
            if (!slot.bufferQueue.empty()) {
                bufferFrame = slot.bufferQueue.front();
                slot.bufferQueue.pop_front();
                hasBufferFrame = true;
            } else {
                if (slot.stop) break;
                width = slot.width;
                height = slot.height;
                texture = slot.texture;
                commandBuffer = slot.commandBuffer;
                renderLayer = slot.renderLayer;
                logicalWidth = slot.renderLogicalWidth;
                logicalHeight = slot.renderLogicalHeight;
                renderJob = slot.renderJob;
                slot.texture = nullptr;
                slot.commandBuffer = 0;
                slot.renderLayer = nullptr;
                slot.renderJob = false;
                if (!texture && !renderLayer) frame.swap(slot.buffer);
                slot.pending = false;
            }
        }
        if (hasBufferFrame) {
            const auto waitStart = std::chrono::steady_clock::now();
            bool waitOk = true;
            if (bufferFrame.commandBuffer) {
                waitOk = hm_metal_objc_command_buffer_wait(bufferFrame.commandBuffer, 60000) == 0;
                hm_metal_objc_command_buffer_release(bufferFrame.commandBuffer);
            }
            const auto waitDone = std::chrono::steady_clock::now();
            bool newerPending = false;
            {
                std::lock_guard<std::mutex> lock(slot.mutex);
                newerPending = !slot.bufferQueue.empty();
            }
            bool ok = false;
            if (newerPending) {
                slot.dropped.fetch_add(1, std::memory_order_relaxed);
                ok = true;
            } else if (waitOk && bufferFrame.buffer) {
                const auto *pixels = static_cast<const uint8_t *>(
                    hm_metal_objc_buffer_contents(bufferFrame.buffer));
                const size_t bufSize = static_cast<size_t>(bufferFrame.stride) * bufferFrame.height;
                if (pixels) {
                    const auto presentStart = std::chrono::steady_clock::now();
                    const auto presented = hm_harmony_surface_present_layer_snapshot(
                        pixels, bufSize, bufferFrame.width, bufferFrame.height, bufferFrame.stride);
                    ok = presented.success;
                    const auto presentDone = std::chrono::steady_clock::now();
                    static unsigned bufPresentLogs = 0;
                    if (bufPresentLogs < 12 || (bufPresentLogs & 63) == 0) {
                        using Ms = std::chrono::duration<double, std::milli>;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                            "async buffer present guest=%{public}llu ok=%{public}d wait=%{public}.1fms present=%{public}.1fms",
                            (unsigned long long)session->logicalPid, ok ? 1 : 0,
                            Ms(waitDone - waitStart).count(),
                            Ms(presentDone - presentStart).count());
                    }
                    ++bufPresentLogs;
                }
            }
            RecycleReadbackBuffer(slot, bufferFrame.buffer, bufferFrame.width, bufferFrame.height,
                bufferFrame.stride);
            slot.inFlight.fetch_sub(1, std::memory_order_acq_rel);
            slot.spaceReady.notify_one();
            if (!newerPending) {
                if (ok) {
                    slot.completed.fetch_add(1, std::memory_order_relaxed);
                    LogPresentedFrame(*session);
                    LogFrameTimeline(*session);
                } else {
                    slot.failures.fetch_add(1, std::memory_order_relaxed);
                }
            }
            continue;
        }
        if (renderJob && renderLayer) {
            // Full render off the guest main thread. CATransaction lock
            // keeps the layer tree stable while CARenderer encodes it.
            GuestSceneCalls calls;
            void *transaction = calls.getClass("CATransaction");
            if (transaction) calls.callObjects(transaction, "lock", nullptr);
            const auto renderStart = std::chrono::steady_clock::now();
            void *renderedTexture = nullptr;
            void *copyBuffer = nullptr;
            char renderError[256] {};
            const int renderResult = hm_ca_renderer_render_layer_deferred(renderLayer, nullptr,
                width, height, logicalWidth, logicalHeight, renderError, sizeof(renderError),
                &renderedTexture, &copyBuffer);
            if (transaction) calls.callObjects(transaction, "unlock", nullptr);
            const auto renderDone = std::chrono::steady_clock::now();
            calls.callObjects(renderLayer, "release", nullptr);
            slot.textureBusy.store(false, std::memory_order_release);
            if (copyBuffer) {
                // The copy of the rendered frame was submitted on the render
                // queue; wait for it before the pixels are read back.
                const uint64_t handle = reinterpret_cast<uint64_t>(copyBuffer);
                hm_metal_objc_command_buffer_wait(handle, 60000);
                hm_metal_objc_command_buffer_release(handle);
            }
            bool ok = renderResult == 0 && renderedTexture;
            if (ok) {
                const size_t size = static_cast<size_t>(width) * height * 4;
                if (frame.size() != size) frame.resize(size);
                ok = hm_ca_renderer_readback_texture(renderedTexture, frame.data(), size, width, height) == 0;
                if (ok) {
                    const auto presented = hm_harmony_surface_present_layer_snapshot(
                        frame.data(), size, width, height, width * 4);
                    ok = presented.success;
                }
                hm_ca_renderer_release_texture(renderedTexture);
            } else if (renderedTexture) {
                hm_ca_renderer_release_texture(renderedTexture);
            }
            {
                using Ms = std::chrono::duration<double, std::milli>;
                static unsigned jobLogs = 0;
                if (jobLogs < 12) {
                    ++jobLogs;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                        "async render job guest=%{public}llu carender=%{public}.1fms ok=%{public}d total=%{public}.1fms",
                        (unsigned long long)session->logicalPid, Ms(renderDone - renderStart).count(),
                        ok ? 1 : 0,
                        Ms(std::chrono::steady_clock::now() - renderStart).count());
                }
            }
            if (ok) {
                slot.completed.fetch_add(1, std::memory_order_relaxed);
                LogPresentedFrame(*session);
                LogFrameTimeline(*session);
            } else {
                slot.failures.fetch_add(1, std::memory_order_relaxed);
            }
            continue;
        }
        // Align each readback row to 64 bytes: the tight 5088-byte rows are
        // not word aligned, and the backend copies row by row.
        static const bool alignRows = [] {
            FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-no-align-rows", "r");
            if (!file) return true;
            int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
            std::fclose(file); return parsed ? value == 1 : true;
        }();
        const uint32_t tightStride = width * 4;
        const uint32_t readStride = alignRows ? ((tightStride + 63u) & ~63u) : tightStride;
        const size_t size = static_cast<size_t>(readStride) * (height - 1) + tightStride;
        bool ok = false;
        if (texture) {
            // Deferred readback: getBytes on the worker thread, then present.
            if (commandBuffer) {
                // The copy of the rendered frame was submitted on the render
                // queue. Wait for it here, off the guest main thread, so the
                // pixels are complete before they are read back.
                hm_metal_objc_command_buffer_wait(commandBuffer, 60000);
                hm_metal_objc_command_buffer_release(commandBuffer);
            }
            if (frame.size() != size) frame.resize(size);
            const auto readStart = std::chrono::steady_clock::now();
            ok = hm_ca_renderer_readback_texture_strided(texture, frame.data(), size, width, height,
                readStride) == 0;
            const auto readDone = std::chrono::steady_clock::now();
            {
                static unsigned readLogs = 0;
                if (readLogs < 10) {
                    ++readLogs;
                    using Ms = std::chrono::duration<double, std::milli>;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                        "async readback guest=%{public}llu ok=%{public}d getBytes=%{public}.1fms",
                        (unsigned long long)session->logicalPid, ok ? 1 : 0,
                        Ms(readDone - readStart).count());
                }
            }
            if (ok) {
                const auto presentStart = std::chrono::steady_clock::now();
                const auto presented = hm_harmony_surface_present_layer_snapshot(
                    frame.data(), size, width, height, readStride);
                ok = presented.success;
                const auto presentDone = std::chrono::steady_clock::now();
                {
                    static unsigned presentLogs = 0;
                    if (presentLogs < 10) {
                        ++presentLogs;
                        using Ms = std::chrono::duration<double, std::milli>;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                            "async present guest=%{public}llu ok=%{public}d present=%{public}.1fms",
                            (unsigned long long)session->logicalPid, ok ? 1 : 0,
                            Ms(presentDone - presentStart).count());
                    }
                }
            }
            // Release the tenant keep and free the target texture for the
            // next render pass.
            hm_ca_renderer_release_texture(texture);
            slot.textureBusy.store(false, std::memory_order_release);
            slot.inFlight.fetch_sub(1, std::memory_order_acq_rel);
        } else {
            if (frame.size() != size) { slot.failures.fetch_add(1, std::memory_order_relaxed); continue; }
            const auto presented = hm_harmony_surface_present_layer_snapshot(
                frame.data(), size, width, height, width * 4);
            ok = presented.success;
        }
        if (ok) {
            slot.completed.fetch_add(1, std::memory_order_relaxed);
            LogPresentedFrame(*session);
            LogFrameTimeline(*session);
        } else {
            slot.failures.fetch_add(1, std::memory_order_relaxed);
        }
    }
    return nullptr;
}


bool EnsurePresentWorker(GuestSessionState &session)
{
    auto &slot = session.presentSlot;
    if (slot.started) return true;
    slot.stop = false;
    if (pthread_create(&slot.thread, nullptr, PresentWorkerMain, &session) != 0) return false;
    slot.started = true;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Async presenter started guest=%{public}llu", (unsigned long long)session.logicalPid);
    return true;
}

// Hands an owned host backend texture handle to the presenter. The caller
// retains ownership on failure and releases it after synchronous fallback.
bool SubmitTextureToPresenter(GuestSessionState &session, void *texture, uint64_t commandBuffer,
    uint32_t width, uint32_t height)
{
    if (!texture) return false;
    auto &slot = session.presentSlot;
    if (!EnsurePresentWorker(session)) return false;
    void *replaced = nullptr;
    uint64_t replacedBuffer = 0;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        if (slot.pending) slot.dropped.fetch_add(1, std::memory_order_relaxed);
        replaced = slot.texture;
        replacedBuffer = slot.commandBuffer;
        slot.texture = texture;
        slot.commandBuffer = commandBuffer;
        slot.width = width;
        slot.height = height;
        slot.pending = true;
    }
    if (replaced) {
        hm_ca_renderer_release_texture(replaced);
        slot.inFlight.fetch_sub(1, std::memory_order_acq_rel);
    }
    if (replacedBuffer) hm_metal_objc_command_buffer_release(replacedBuffer);
    slot.submitted.fetch_add(1, std::memory_order_relaxed);
    slot.ready.notify_one();
    return true;
}

uint64_t AcquireReadbackBuffer(GuestSessionState &session, uint32_t width, uint32_t height,
    uint32_t stride)
{
    auto &slot = session.presentSlot;
    if (!EnsurePresentWorker(session)) return 0;
    std::vector<uint64_t> stale;
    uint64_t acquired = 0;
    bool shouldAllocate = false;
    {
        std::unique_lock<std::mutex> lock(slot.mutex);
        if (slot.poolWidth != width || slot.poolHeight != height || slot.poolStride != stride) {
            stale.swap(slot.freeReadbackBuffers);
            slot.poolAllocated = slot.poolAllocated > stale.size()
                ? static_cast<uint32_t>(slot.poolAllocated - stale.size())
                : 0;
            slot.poolWidth = width;
            slot.poolHeight = height;
            slot.poolStride = stride;
        }
        auto waitUntil = std::chrono::steady_clock::now() + std::chrono::milliseconds(50);
        while (!slot.stop && slot.freeReadbackBuffers.empty() && slot.poolAllocated >= 3) {
            if (slot.spaceReady.wait_until(lock, waitUntil) == std::cv_status::timeout) break;
        }
        if (!slot.freeReadbackBuffers.empty()) {
            acquired = slot.freeReadbackBuffers.back();
            slot.freeReadbackBuffers.pop_back();
        } else if (!slot.stop && slot.poolAllocated < 3) {
            ++slot.poolAllocated;
            shouldAllocate = true;
        }
    }
    for (uint64_t handle : stale) hm_metal_objc_buffer_release(handle);
    if (shouldAllocate) {
        const size_t bytes = static_cast<size_t>(stride) * height;
        acquired = hm_ca_renderer_create_readback_buffer(bytes);
        if (!acquired) {
            std::lock_guard<std::mutex> lock(slot.mutex);
            if (slot.poolAllocated > 0) --slot.poolAllocated;
            slot.spaceReady.notify_one();
        }
    }
    return acquired;
}

bool SubmitReadbackBufferToPresenter(GuestSessionState &session, uint64_t buffer,
    uint64_t commandBuffer, uint32_t width, uint32_t height, uint32_t stride)
{
    if (!buffer || !commandBuffer) return false;
    auto &slot = session.presentSlot;
    if (!EnsurePresentWorker(session)) return false;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        slot.bufferQueue.push_back({buffer, commandBuffer, width, height, stride});
    }
    slot.submitted.fetch_add(1, std::memory_order_relaxed);
    slot.ready.notify_one();
    return true;
}

// Hands a RETAINED root layer to the worker, which renders it (under a
// CATransaction lock), reads the texture back and presents. Returns false
// when the worker is still busy with the previous frame.
bool SubmitRenderJob(GuestSessionState &session, void *layer, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight)
{
    if (!layer) return false;
    auto &slot = session.presentSlot;
    if (!EnsurePresentWorker(session)) return false;
    GuestSceneCalls calls;
    void *retained = calls.callObjects(layer, "retain", nullptr);
    if (!retained) return false;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        if (slot.pending) slot.dropped.fetch_add(1, std::memory_order_relaxed);
        slot.renderLayer = retained;
        slot.renderJob = true;
        slot.width = width;
        slot.height = height;
        slot.renderLogicalWidth = logicalWidth;
        slot.renderLogicalHeight = logicalHeight;
        slot.pending = true;
    }
    slot.submitted.fetch_add(1, std::memory_order_relaxed);
    slot.renderJobs.fetch_add(1, std::memory_order_relaxed);
    slot.ready.notify_one();
    return true;
}

// Returns true when the frame was handed to the worker. When the worker
// has not consumed the previous frame yet, the new one replaces it.
bool SubmitFrameToPresenter(GuestSessionState &session, uint32_t width, uint32_t height)
{
    auto &slot = session.presentSlot;
    const size_t size = static_cast<size_t>(width) * height * 4;
    if (session.sceneFramePixels.size() != size) return false;
    if (!EnsurePresentWorker(session)) return false;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        if (slot.pending) slot.dropped.fetch_add(1, std::memory_order_relaxed);
        if (slot.buffer.size() != size) slot.buffer.resize(size);
        std::memcpy(slot.buffer.data(), session.sceneFramePixels.data(), size);
        slot.width = width;
        slot.height = height;
        slot.pending = true;
    }
    slot.submitted.fetch_add(1, std::memory_order_relaxed);
    slot.ready.notify_one();
    return true;
}

struct ExpiredLayerAnimation {
    void *layer = nullptr;
    void *key = nullptr;
    void *animation = nullptr;
};

struct TrackedRemovedAnim {
    void *delegate = nullptr;
    double endMediaTime = 0.0;
    bool didStopCalled = false;
};

struct AnimDidStopHookState {
    uint64_t cacheBase = 0;
    std::unordered_map<void *, void *> origImpsByMethod;
    std::unordered_map<void *, double> naturallyCompletedAnims;
    std::unordered_map<void *, TrackedRemovedAnim> trackedRemovedAnims;
    std::vector<std::pair<void *, void *>> cancelledAnims;
    std::unordered_set<void *> startedAnims;
    std::unordered_set<void *> completedNonRemovedAnims;
    std::unordered_map<void *, double> firstSeenStartTimes;
    std::unordered_map<void *, uint64_t> firstSeenGeneration;
};

thread_local AnimDidStopHookState gAnimHook;
thread_local bool gInternalRemovingAnim = false;
thread_local bool gDeliveringCancelStop = false;

void EnsureAnimationDidStopHook(GuestSceneCalls &calls, void *delegate);

void QueueCancelledAnimation(GuestSceneCalls &calls, void *prevAnim)
{
    if (!prevAnim) return;
    gAnimHook.naturallyCompletedAnims.erase(prevAnim);
    auto trackedIt = gAnimHook.trackedRemovedAnims.find(prevAnim);
    if (trackedIt != gAnimHook.trackedRemovedAnims.end()) {
        if (trackedIt->second.didStopCalled) return;
        trackedIt->second.didStopCalled = true;
    }
    if (gAnimHook.completedNonRemovedAnims.count(prevAnim) != 0) return;
    void *delegate = calls.callObject(prevAnim, "delegate");
    if (!delegate) return;
    const auto retain = reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CFRetain"));
    if (!retain) return;
    EnsureAnimationDidStopHook(calls, delegate);
    retain(prevAnim);
    retain(delegate);
    gAnimHook.cancelledAnims.emplace_back(prevAnim, delegate);
}

// Track every delegate-bearing CAAnimation at the moment it is attached, not
// only when the render walk happens to visit its layer. A deleted
// UICollectionViewCell leaves the visible tree mid-animation; without this its
// UIViewAnimationState never completes and keeps the scroll view's
// removedOnCompletion=NO bounds animation pinned, freezing scrolling.
void GuardLayerAddAnimation(void *self, void *selector, void *anim, void *key)
{
    GuestX18Guard x18Guard;
    const bool onMain = !guestWorker && self && key &&
        CurrentSession().rootTid.load(std::memory_order_acquire) == uint64_t(syscall(SYS_gettid));
    void *prevAnim = nullptr;
    const auto retain = onMain ? reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CFRetain")) : nullptr;
    const auto release = onMain ? reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease")) : nullptr;
    if (onMain && retain) {
        GuestSceneCalls preCalls;
        prevAnim = preCalls.callObjects(self, "animationForKey:", key);
        if (prevAnim) retain(prevAnim);
    }
    using AddAnimFn = void (*)(void *, void *, void *, void *);
    if (void *orig = CurrentSession().origLayerAddAnimationImp.load(std::memory_order_acquire)) {
        reinterpret_cast<AddAnimFn>(orig)(self, selector, anim, key);
    }
    // Bookkeeping lives on the guest main (render) thread only.
    if (!onMain || !anim) {
        if (prevAnim && release) release(prevAnim);
        return;
    }
    GuestSceneCalls calls;
    void *stored = calls.callObjects(self, "animationForKey:", key);
    if (prevAnim) {
        if (prevAnim != stored) {
            QueueCancelledAnimation(calls, prevAnim);
        }
        if (release) release(prevAnim);
    }
    if (!stored) return;
    void *delegate = calls.callObject(stored, "delegate");
    if (!delegate) return;
    void *animCls = calls.getObjectClass(stored);
    using GetDoubleFn = double (*)(void *, void *);
    using GetFloatFn = float (*)(void *, void *);
    const auto getDouble = [&](const char *name) -> double {
        const auto imp = reinterpret_cast<GetDoubleFn>(calls.lookupClassSelector(animCls, calls.selector(name)));
        return imp ? imp(stored, calls.selector(name)) : 0.0;
    };
    const auto getFloat = [&](const char *name) -> float {
        const auto imp = reinterpret_cast<GetFloatFn>(calls.lookupClassSelector(animCls, calls.selector(name)));
        return imp ? imp(stored, calls.selector(name)) : 0.0f;
    };
    const float repeatCount = getFloat("repeatCount");
    const double repeatDuration = getDouble("repeatDuration");
    if (repeatCount >= 1e5f || repeatDuration >= 1e5) return;
    float animSpeed = getFloat("speed");
    if (!std::isfinite(animSpeed) || std::abs(animSpeed) <= 0.001f) return; // paused/scrubbed
    {
        void *selfCls = calls.getObjectClass(self);
        const auto getLayerSpeed = reinterpret_cast<GetFloatFn>(
            calls.lookupClassSelector(selfCls, calls.selector("speed")));
        const float layerSpeed = getLayerSpeed ? getLayerSpeed(self, calls.selector("speed")) : 1.0f;
        if (!std::isfinite(layerSpeed) || std::abs(layerSpeed) <= 0.001f) return; // interactive UIViewPropertyAnimator
    }
    double duration = getDouble("duration");
    if (duration <= 0.0 && calls.lookupClassSelector(animCls, calls.selector("settlingDuration"))) {
        duration = getDouble("settlingDuration");
    }
    if (!std::isfinite(duration) || duration < 0.0) duration = 0.25;
    if (calls.callCountFast(stored, animCls, calls.selector("autoreverses")) != 0) duration *= 2.0;
    if (repeatCount > 0.0f) duration *= double(repeatCount);
    if (repeatDuration > 0.0) duration = repeatDuration;
    using MediaTimeFn = double (*)();
    const auto mediaFn = reinterpret_cast<MediaTimeFn>(SceneGraphicsSymbol("CACurrentMediaTime"));
    const double mediaTime = mediaFn ? mediaFn() : 0.0;
    if (!std::isfinite(mediaTime) || mediaTime <= 0.0) return;
    double beginTime = getDouble("beginTime");
    const double start = (beginTime > mediaTime) ? beginTime : mediaTime;
    const double endMediaTime = start + (duration / double(std::abs(animSpeed)));
    EnsureAnimationDidStopHook(calls, delegate);
    auto trackedIt = gAnimHook.trackedRemovedAnims.find(stored);
    if (trackedIt == gAnimHook.trackedRemovedAnims.end()) {
        const auto retain = reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CFRetain"));
        if (!retain) return;
        retain(stored);
        retain(delegate);
        gAnimHook.trackedRemovedAnims.emplace(stored, TrackedRemovedAnim {delegate, endMediaTime, false});
    } else {
        trackedIt->second.endMediaTime = endMediaTime;
    }
}

void GuardLayerRemoveAnimationForKey(void *self, void *selector, void *key)
{
    GuestX18Guard x18Guard;
    const bool onMain = !gInternalRemovingAnim && !guestWorker && self && key &&
        CurrentSession().rootTid.load(std::memory_order_acquire) == uint64_t(syscall(SYS_gettid));
    void *prevAnim = nullptr;
    const auto retain = onMain ? reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CFRetain")) : nullptr;
    const auto release = onMain ? reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease")) : nullptr;
    if (onMain && retain) {
        GuestSceneCalls preCalls;
        prevAnim = preCalls.callObjects(self, "animationForKey:", key);
        if (prevAnim) retain(prevAnim);
    }
    using RemoveAnimFn = void (*)(void *, void *, void *);
    if (void *orig = CurrentSession().origLayerRemoveAnimationImp.load(std::memory_order_acquire)) {
        reinterpret_cast<RemoveAnimFn>(orig)(self, selector, key);
    }
    if (prevAnim) {
        GuestSceneCalls calls;
        QueueCancelledAnimation(calls, prevAnim);
        if (release) release(prevAnim);
    }
}

void EnsureLayerAddAnimationHook(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    if (session.origLayerAddAnimationImp.load(std::memory_order_acquire) || !hm_guest_pac_is_stripped()) return;
    void *cls = calls.getClass("CALayer");
    if (!cls) return;
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !getImp || !setImp) return;
    void *method = getMethod(cls, calls.selector("addAnimation:forKey:"));
    if (!method) return;
    const uint64_t origAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getImp(method)));
    if (!origAddr || origAddr == reinterpret_cast<uint64_t>(&GuardLayerAddAnimation)) return;
    session.origLayerAddAnimationImp.store(reinterpret_cast<void *>(origAddr), std::memory_order_release);
    setImp(method, reinterpret_cast<void *>(&GuardLayerAddAnimation));
    void *remMethod = getMethod(cls, calls.selector("removeAnimationForKey:"));
    if (remMethod) {
        const uint64_t remOrig = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getImp(remMethod)));
        if (remOrig && remOrig != reinterpret_cast<uint64_t>(&GuardLayerRemoveAnimationForKey)) {
            session.origLayerRemoveAnimationImp.store(reinterpret_cast<void *>(remOrig), std::memory_order_release);
            setImp(remMethod, reinterpret_cast<void *>(&GuardLayerRemoveAnimationForKey));
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAnim",
        "Hooked CALayer addAnimation:forKey: orig=0x%{public}llx remove=0x%{public}llx",
        (unsigned long long)origAddr,
        (unsigned long long)reinterpret_cast<uintptr_t>(session.origLayerRemoveAnimationImp.load(std::memory_order_acquire)));
}

void GuardWindowMakeKeyAndVisible(void *self, void *cmd)
{
    GuestX18Guard x18Guard;
    void *orig = CurrentSession().origWindowMakeKeyAndVisibleImp.load(std::memory_order_acquire);
    if (self) {
        GuestSceneCalls calls;
        const char *wCls = calls.getClassName(calls.getObjectClass(self));
        const bool isSystemWin = wCls && (std::strstr(wCls, "Keyboard") != nullptr ||
            std::strstr(wCls, "TextEffects") != nullptr ||
            std::strstr(wCls, "Snapshot") != nullptr ||
            std::strstr(wCls, "StatusBar") != nullptr);
        if (!isSystemWin) {
            void *curScene = calls.lookup(self, "windowScene") ? calls.callObject(self, "windowScene") : nullptr;
            auto *mainWin = reinterpret_cast<void *>(CurrentSession().g_establishedWindow.load(std::memory_order_acquire));
            void *scene = (mainWin && calls.lookup(mainWin, "windowScene"))
                ? calls.callObject(mainWin, "windowScene") : nullptr;
            if (!curScene && scene && calls.lookup(self, "setWindowScene:")) {
                calls.callObjects(self, "setWindowScene:", scene);
                curScene = scene;
            }
            void *wLayer = calls.callObject(self, "layer");
            void *supLayer = wLayer ? calls.callObject(wLayer, "superlayer") : nullptr;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "makeKeyAndVisible win=%{public}p class=%{public}s scene=%{public}p supLayer=%{public}p",
                self, wCls ? wCls : "?", curScene, supLayer);
        }
    }
    if (orig) {
        SyncCurrentGuestX18();
        reinterpret_cast<void (*)(void *, void *)>(orig)(self, cmd);
    }
}

void EnsureWindowMakeKeyAndVisibleHook(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    if (session.origWindowMakeKeyAndVisibleImp.load(std::memory_order_acquire) || !hm_guest_pac_is_stripped()) return;
    void *cls = calls.getClass("UIWindow");
    if (!cls) return;
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !getImp || !setImp) return;
    void *method = getMethod(cls, calls.selector("makeKeyAndVisible"));
    if (!method) return;
    const uint64_t origAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getImp(method)));
    if (!origAddr || origAddr == reinterpret_cast<uint64_t>(&GuardWindowMakeKeyAndVisible)) return;
    session.origWindowMakeKeyAndVisibleImp.store(reinterpret_cast<void *>(origAddr), std::memory_order_release);
    setImp(method, reinterpret_cast<void *>(&GuardWindowMakeKeyAndVisible));
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Hooked UIWindow makeKeyAndVisible orig=0x%{public}llx", (unsigned long long)origAddr);
}

void ResetAnimHookIfSessionChanged(uint64_t cacheBase)
{
    if (gAnimHook.cacheBase == cacheBase) return;
    gAnimHook = {};
    gAnimHook.cacheBase = cacheBase;
    auto &session = CurrentSession();
    session.origLayerAddAnimationImp.store(nullptr, std::memory_order_release);
    session.origLayerRemoveAnimationImp.store(nullptr, std::memory_order_release);
    session.origWindowMakeKeyAndVisibleImp.store(nullptr, std::memory_order_release);
}

void GuardAnimationDidStop(void *self, void *selector, void *anim, bool finished)
{
    GuestX18Guard x18Guard;
    using GetClassFn = void *(*)(void *);
    using GetMethodFn = void *(*)(void *, void *);
    using DidStopFn = void (*)(void *, void *, void *, bool);
    const auto getObjClass = reinterpret_cast<GetClassFn>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    void *cls = (self && getObjClass) ? getObjClass(self) : nullptr;
    void *method = (cls && getMethod) ? getMethod(cls, selector) : nullptr;
    void *orig = nullptr;
    if (method) {
        const auto it = gAnimHook.origImpsByMethod.find(method);
        if (it != gAnimHook.origImpsByMethod.end()) orig = it->second;
    }
    if (anim && !gDeliveringCancelStop) {
        auto trackedIt = gAnimHook.trackedRemovedAnims.find(anim);
        if (trackedIt != gAnimHook.trackedRemovedAnims.end()) {
            trackedIt->second.didStopCalled = true;
            if (!finished) {
                using MediaTimeFn = double (*)();
                const auto mediaFn = reinterpret_cast<MediaTimeFn>(SceneGraphicsSymbol("CACurrentMediaTime"));
                const double now = mediaFn ? mediaFn() : 0.0;
                if (now > 0.0 && now >= trackedIt->second.endMediaTime - 0.025) {
                    finished = true;
                }
            }
        }
        if (!finished) {
            const auto it = gAnimHook.naturallyCompletedAnims.find(anim);
            if (it != gAnimHook.naturallyCompletedAnims.end()) {
                gAnimHook.naturallyCompletedAnims.erase(it);
                finished = true;
            }
        }
    }
    if (orig) {
        reinterpret_cast<DidStopFn>(orig)(self, selector, anim, finished);
    }
}

void EnsureAnimationDidStopHook(GuestSceneCalls &calls, void *delegate)
{
    if (!delegate || !hm_guest_pac_is_stripped()) return;
    void *cls = calls.getObjectClass(delegate);
    if (!cls) return;
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !getImp || !setImp) return;
    void *sel = calls.selector("animationDidStop:finished:");
    void *method = getMethod(cls, sel);
    if (!method) return;
    if (gAnimHook.origImpsByMethod.find(method) != gAnimHook.origImpsByMethod.end()) return;
    const uint64_t origAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getImp(method)));
    if (!origAddr || origAddr == reinterpret_cast<uint64_t>(&GuardAnimationDidStop)) return;
    gAnimHook.origImpsByMethod.emplace(method, reinterpret_cast<void *>(origAddr));
    setImp(method, reinterpret_cast<void *>(&GuardAnimationDidStop));
    static std::atomic<unsigned> hookLogs {0};
    if (hookLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAnim",
            "Hooked animationDidStop:finished: class=%{public}s method=%{public}p orig=0x%{public}llx",
            calls.getClassName(cls), method, (unsigned long long)origAddr);
    }
}

double EffectiveLayerSpeed(GuestSceneCalls &calls, void *layer)
{
    using GetFloat = float (*)(void *, void *);
    void *const selSpeed = calls.selector("speed");
    void *const selSuper = calls.selector("superlayer");
    double speed = 1.0;
    void *cur = layer;
    for (int depth = 0; cur && depth < 32; ++depth) {
        void *cls = calls.getObjectClass(cur);
        if (const auto imp = reinterpret_cast<GetFloat>(calls.lookupClassSelector(cls, selSpeed))) {
            const float s = imp(cur, selSpeed);
            if (!std::isfinite(s) || std::abs(s) <= 0.001f) return 0.0;
            speed *= double(s);
        }
        cur = calls.callObjectFast(cur, cls, selSuper);
    }
    return speed;
}

void InspectLayerAnimations(GuestSceneCalls &calls, void *layer, void *animKeys,
    double &mediaTime, uint64_t generation, bool &anyActiveFinite,
    std::vector<ExpiredLayerAnimation> &expired)
{
    if (!layer || !animKeys) return;
    if (mediaTime == 0.0) {
        using MediaTimeFn = double (*)();
        const auto mediaFn = reinterpret_cast<MediaTimeFn>(SceneGraphicsSymbol("CACurrentMediaTime"));
        if (!mediaFn) return;
        mediaTime = mediaFn();
        if (!std::isfinite(mediaTime) || mediaTime <= 0.0) return;
    }
    const double layerSpeed = EffectiveLayerSpeed(calls, layer);
    using ConvertTimeFn = double (*)(void *, void *, double, void *);
    using GetDoubleFn = double (*)(void *, void *);
    using GetFloatFn = float (*)(void *, void *);
    double localNow = mediaTime;
    if (const auto convImp = reinterpret_cast<ConvertTimeFn>(calls.lookup(layer, "convertTime:fromLayer:"))) {
        const double t = convImp(layer, calls.selector("convertTime:fromLayer:"), mediaTime, nullptr);
        if (std::isfinite(t)) localNow = t;
    }
    void *const keysCls = calls.getObjectClass(animKeys);
    const unsigned long count = calls.callCountFast(animKeys, keysCls, calls.selector("count"));
    for (unsigned long i = 0; i < count; ++i) {
        void *key = calls.callObjects(animKeys, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
        if (!key) continue;
        void *anim = calls.callObjects(layer, "animationForKey:", key);
        if (!anim) continue;
        void *const animCls = calls.getObjectClass(anim);
        const auto getDouble = [&](const char *name) -> double {
            const auto imp = reinterpret_cast<GetDoubleFn>(calls.lookupClassSelector(animCls, calls.selector(name)));
            return imp ? imp(anim, calls.selector(name)) : 0.0;
        };
        const auto getFloat = [&](const char *name) -> float {
            const auto imp = reinterpret_cast<GetFloatFn>(calls.lookupClassSelector(animCls, calls.selector(name)));
            return imp ? imp(anim, calls.selector(name)) : 0.0f;
        };
        const float animSpeed = getFloat("speed");
        const float repeatCount = getFloat("repeatCount");
        const double repeatDuration = getDouble("repeatDuration");
        if (repeatCount >= 1e5f || repeatDuration >= 1e5) continue; // infinite repeat
        if (gAnimHook.completedNonRemovedAnims.find(anim) != gAnimHook.completedNonRemovedAnims.end()) {
            gAnimHook.firstSeenGeneration[anim] = generation;
            continue;
        }
        if (layerSpeed <= 0.001 || !std::isfinite(animSpeed) || std::abs(animSpeed) <= 0.001f) {
            // Paused / interactive scrubbing animator (e.g. UIViewPropertyAnimator).
            anyActiveFinite = true;
            continue;
        }
        // Notify delegate animationDidStart: once when a running animation starts.
        if (gAnimHook.startedAnims.insert(anim).second) {
            void *delegate = calls.callObject(anim, "delegate");
            if (delegate) {
                using DidStartFn = void (*)(void *, void *, void *);
                if (void *imp = calls.lookup(delegate, "animationDidStart:")) {
                    reinterpret_cast<DidStartFn>(imp)(delegate, calls.selector("animationDidStart:"), anim);
                }
            }
        }
        const double beginTime = getDouble("beginTime");
        double duration = getDouble("duration");
        if (duration <= 0.0 && calls.lookupClassSelector(animCls, calls.selector("settlingDuration"))) {
            duration = getDouble("settlingDuration");
        }
        if (!std::isfinite(duration) || duration < 0.0) duration = 0.0;
        const bool autoreverses = calls.callCountFast(anim, animCls, calls.selector("autoreverses")) != 0;
        if (autoreverses) duration *= 2.0;
        if (repeatCount > 0.0f) duration *= double(repeatCount);
        if (repeatDuration > 0.0) duration = repeatDuration;

        gAnimHook.firstSeenGeneration[anim] = generation;
        double startTime = beginTime;
        if (!(startTime > 0.0)) {
            auto it = gAnimHook.firstSeenStartTimes.find(anim);
            if (it == gAnimHook.firstSeenStartTimes.end()) {
                gAnimHook.firstSeenStartTimes.emplace(anim, localNow);
                startTime = localNow;
            } else {
                startTime = it->second;
            }
        }
        const double endTime = startTime + (duration / double(std::abs(animSpeed)));
        const double endMediaTime = mediaTime + (endTime - localNow) / layerSpeed;
        const bool removedOnCompletion = (calls.callCountFast(anim, animCls, calls.selector("isRemovedOnCompletion")) & 0xFF) != 0;
        (void)removedOnCompletion;
        {
            auto trackedIt = gAnimHook.trackedRemovedAnims.find(anim);
            if (trackedIt == gAnimHook.trackedRemovedAnims.end()) {
                void *delegate = calls.callObject(anim, "delegate");
                if (delegate) {
                    EnsureAnimationDidStopHook(calls, delegate);
                    const auto retain = reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CFRetain"));
                    if (retain) {
                        retain(anim);
                        retain(delegate);
                    }
                    gAnimHook.trackedRemovedAnims.emplace(anim, TrackedRemovedAnim {delegate, endMediaTime, false});
                }
            } else {
                trackedIt->second.endMediaTime = endMediaTime;
            }
        }
        if (localNow < endTime) {
            anyActiveFinite = true;
        } else {
            expired.push_back(ExpiredLayerAnimation {layer, key, anim});
        }
    }
}

bool CompleteExpiredAnimations(GuestSceneCalls &calls,
    const std::vector<ExpiredLayerAnimation> &expired, double mediaTime, uint64_t generation)
{
    bool completedAny = !expired.empty();
    if (mediaTime == 0.0 && !gAnimHook.trackedRemovedAnims.empty()) {
        using MediaTimeFn = double (*)();
        if (const auto mediaFn = reinterpret_cast<MediaTimeFn>(SceneGraphicsSymbol("CACurrentMediaTime"))) {
            mediaTime = mediaFn();
        }
    }
    const auto retain = reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CFRetain"));
    const auto release = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
    if (!gAnimHook.cancelledAnims.empty()) {
        std::vector<std::pair<void *, void *>> cancelled;
        cancelled.swap(gAnimHook.cancelledAnims);
        for (const auto &[anim, delegate] : cancelled) {
            completedAny = true;
            using DidStopFn = void (*)(void *, void *, void *, bool);
            if (void *imp = calls.lookup(delegate, "animationDidStop:finished:")) {
                const bool prevCancel = gDeliveringCancelStop;
                gDeliveringCancelStop = true;
                reinterpret_cast<DidStopFn>(imp)(delegate, calls.selector("animationDidStop:finished:"),
                    anim, false);
                gDeliveringCancelStop = prevCancel;
            }
            if (release) {
                release(delegate);
                release(anim);
            }
        }
    }
    for (const auto &item : expired) {
        if (!item.layer || !item.key || !item.animation) continue;
        if (retain) {
            retain(item.layer);
            retain(item.key);
            retain(item.animation);
        }
        const bool removedOnCompletion = (calls.callCount(item.animation, "isRemovedOnCompletion") & 0xFF) != 0;
        void *delegate = calls.callObject(item.animation, "delegate");
        bool fired = false;
        if (removedOnCompletion) {
            if (delegate) {
                EnsureAnimationDidStopHook(calls, delegate);
                gAnimHook.naturallyCompletedAnims[item.animation] = mediaTime;
            }
            const bool prevInternal = gInternalRemovingAnim;
            gInternalRemovingAnim = true;
            calls.callObjects(item.layer, "removeAnimationForKey:", item.key);
            gInternalRemovingAnim = prevInternal;
            // If CARenderer/CALayer removed it without invoking delegate, deliver finished:YES directly.
            auto trackedIt = gAnimHook.trackedRemovedAnims.find(item.animation);
            if (delegate && (trackedIt == gAnimHook.trackedRemovedAnims.end() || !trackedIt->second.didStopCalled)) {
                if (trackedIt != gAnimHook.trackedRemovedAnims.end()) trackedIt->second.didStopCalled = true;
                gAnimHook.naturallyCompletedAnims.erase(item.animation);
                using DidStopFn = void (*)(void *, void *, void *, bool);
                if (void *imp = calls.lookup(delegate, "animationDidStop:finished:")) {
                    reinterpret_cast<DidStopFn>(imp)(delegate, calls.selector("animationDidStop:finished:"),
                        item.animation, true);
                }
            }
            fired = true;
        } else if (gAnimHook.completedNonRemovedAnims.insert(item.animation).second) {
            fired = true;
            auto trackedIt = gAnimHook.trackedRemovedAnims.find(item.animation);
            const bool alreadyStopped = trackedIt != gAnimHook.trackedRemovedAnims.end() && trackedIt->second.didStopCalled;
            if (trackedIt != gAnimHook.trackedRemovedAnims.end()) trackedIt->second.didStopCalled = true;
            if (delegate && !alreadyStopped) {
                using DidStopFn = void (*)(void *, void *, void *, bool);
                if (void *imp = calls.lookup(delegate, "animationDidStop:finished:")) {
                    reinterpret_cast<DidStopFn>(imp)(delegate, calls.selector("animationDidStop:finished:"),
                        item.animation, true);
                }
            }
        }
        static std::atomic<unsigned> completeLogs {0};
        if (fired && completeLogs.fetch_add(1, std::memory_order_relaxed) < 40) {
            const char *keyStr = reinterpret_cast<const char *>(calls.callObject(item.key, "UTF8String"));
            void *stillPresent = calls.callObjects(item.layer, "animationForKey:", item.key);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAnim",
                "Completed CAAnimation key=%{public}s layer=%{public}p removed=%{public}d delegate=%{public}s(%{public}p) stillOnLayer=%{public}d",
                keyStr ? keyStr : "?", item.layer, int(removedOnCompletion),
                delegate ? calls.getClassName(calls.getObjectClass(delegate)) : "nil", delegate,
                int(stillPresent != nullptr));
        }
        if (release) {
            release(item.animation);
            release(item.key);
            release(item.layer);
        }
    }
    // Sweep: forget per-frame bookkeeping for animations no longer on any
    // visited layer, then deliver finished:YES for tracked animations whose
    // layer left the tree (deleted cell) once their end time has passed, so a
    // shared UIViewAnimationState completes and releases the scroll view.
    std::vector<std::pair<void *, void *>> silentlyExpired;
    for (auto it = gAnimHook.firstSeenGeneration.begin(); it != gAnimHook.firstSeenGeneration.end();) {
        if (it->second != generation) {
            void *anim = it->first;
            gAnimHook.firstSeenStartTimes.erase(anim);
            gAnimHook.startedAnims.erase(anim);
            gAnimHook.completedNonRemovedAnims.erase(anim);
            it = gAnimHook.firstSeenGeneration.erase(it);
        } else {
            ++it;
        }
    }
    for (auto it = gAnimHook.trackedRemovedAnims.begin(); it != gAnimHook.trackedRemovedAnims.end();) {
        void *anim = it->first;
        const bool seenThisFrame = gAnimHook.firstSeenGeneration.count(anim) != 0;
        if (seenThisFrame) { ++it; continue; }
        if (it->second.didStopCalled) {
            if (release) {
                if (it->second.delegate) release(it->second.delegate);
                release(anim);
            }
            it = gAnimHook.trackedRemovedAnims.erase(it);
        } else if (mediaTime > 0.0 && mediaTime >= it->second.endMediaTime - 0.015) {
            it->second.didStopCalled = true;
            if (it->second.delegate) silentlyExpired.emplace_back(anim, it->second.delegate);
            else if (release) release(anim);
            it = gAnimHook.trackedRemovedAnims.erase(it);
        } else {
            ++it;
        }
    }
    for (const auto &[anim, delegate] : silentlyExpired) {
        completedAny = true;
        static std::atomic<unsigned> silentLogs {0};
        if (silentLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAnim",
                "SilentlyExpired CAAnimation anim=%{public}p delegate=%{public}s(%{public}p)",
                anim, delegate ? calls.getClassName(calls.getObjectClass(delegate)) : "nil", delegate);
        }
        using DidStopFn = void (*)(void *, void *, void *, bool);
        if (void *imp = calls.lookup(delegate, "animationDidStop:finished:")) {
            reinterpret_cast<DidStopFn>(imp)(delegate, calls.selector("animationDidStop:finished:"),
                anim, true);
        }
        if (release) {
            release(delegate);
            release(anim);
        }
    }
    for (auto it = gAnimHook.naturallyCompletedAnims.begin(); it != gAnimHook.naturallyCompletedAnims.end();) {
        if (mediaTime > 0.0 && (mediaTime - it->second) > 5.0) it = gAnimHook.naturallyCompletedAnims.erase(it);
        else ++it;
    }
    return completedAny;
}

} // namespace

// Emits the same "Continuous frame" record the synchronous path prints, so
// verification tools see frames produced off the guest main thread.

void StopPresentWorker(GuestSessionState &session)
{
    auto &slot = session.presentSlot;
    if (!slot.started) return;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        slot.stop = true;
    }
    slot.ready.notify_all();
    slot.spaceReady.notify_all();
    pthread_join(slot.thread, nullptr);
    while (!slot.bufferQueue.empty()) {
        auto item = slot.bufferQueue.front();
        slot.bufferQueue.pop_front();
        if (item.commandBuffer) hm_metal_objc_command_buffer_release(item.commandBuffer);
        if (item.buffer) hm_metal_objc_buffer_release(item.buffer);
    }
    for (uint64_t handle : slot.freeReadbackBuffers) {
        if (handle) hm_metal_objc_buffer_release(handle);
    }
    slot.freeReadbackBuffers.clear();
    slot.poolAllocated = 0;
    if (slot.texture) {
        hm_ca_renderer_release_texture(slot.texture);
        slot.texture = nullptr;
        slot.textureBusy.store(false, std::memory_order_release);
    }
    if (slot.commandBuffer) {
        hm_metal_objc_command_buffer_release(slot.commandBuffer);
        slot.commandBuffer = 0;
    }
    slot.started = false;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Async presenter stopped guest=%{public}llu submitted=%{public}llu completed=%{public}llu dropped=%{public}llu failures=%{public}llu",
        (unsigned long long)session.logicalPid,
        (unsigned long long)slot.submitted.load(), (unsigned long long)slot.completed.load(),
        (unsigned long long)slot.dropped.load(), (unsigned long long)slot.failures.load());
}

static void UpdateGuestStatusBar(
    GuestSceneCalls &calls, GuestSessionState &session, void *window, void *rootController)
{
    void *nsStringCls = calls.getClass("NSString");
    void *nsBundleCls = calls.getClass("NSBundle");
    if (!nsStringCls || !nsBundleCls) return;

    void *mainBundle = calls.callObject(nsBundleCls, "mainBundle");
    void *infoDict = mainBundle ? calls.callObject(mainBundle, "infoDictionary") : nullptr;

    auto infoValue = [&](const char *key) -> void * {
        if (!infoDict) return nullptr;
        void *nsKey = calls.callObjects(nsStringCls, "stringWithUTF8String:", const_cast<char *>(key));
        return nsKey ? calls.callObjects(infoDict, "objectForKey:", nsKey) : nullptr;
    };
    auto infoBool = [&](const char *key, bool fallback) -> bool {
        void *val = infoValue(key);
        if (!val) return fallback;
        if (calls.lookup(val, "boolValue")) {
            return (calls.callCount(val, "boolValue") & 0xFF) != 0;
        }
        return fallback;
    };

    const bool vcBased = infoBool("UIViewControllerBasedStatusBarAppearance", true);
    const bool plistHidden = infoBool("UIStatusBarHidden", false);
    int32_t plistStyle = 0;
    if (void *styleObj = infoValue("UIStatusBarStyle")) {
        if (calls.lookup(styleObj, "UTF8String")) {
            const char *s = reinterpret_cast<const char *>(calls.callObject(styleObj, "UTF8String"));
            if (s) {
                if (std::strstr(s, "LightContent") || std::strstr(s, "Black")) {
                    plistStyle = 1;
                } else if (std::strstr(s, "DarkContent")) {
                    plistStyle = 3;
                }
            }
        }
    }

    auto findLeafVC = [&](void *root, const char *childSel) -> void * {
        void *vc = root;
        for (int depth = 0; vc && depth < 8; ++depth) {
            void *presented = calls.lookup(vc, "presentedViewController")
                ? calls.callObject(vc, "presentedViewController") : nullptr;
            if (!presented || presented == vc) break;
            if (calls.lookup(presented, "isBeingDismissed") &&
                (calls.callCount(presented, "isBeingDismissed") & 0xFF) != 0) {
                break;
            }
            vc = presented;
        }
        for (int depth = 0; vc && depth < 8; ++depth) {
            void *child = nullptr;
            if (calls.lookup(vc, childSel)) {
                child = calls.callObject(vc, childSel);
            }
            if (!child && calls.lookup(vc, "topViewController")) {
                child = calls.callObject(vc, "topViewController");
            }
            if (!child && calls.lookup(vc, "selectedViewController")) {
                child = calls.callObject(vc, "selectedViewController");
            }
            if (!child || child == vc) break;
            vc = child;
        }
        return vc;
    };

    auto resolveTraitStyle = [&](void *target) -> int32_t {
        if (!target || !calls.lookup(target, "traitCollection")) return 0;
        void *tc = calls.callObject(target, "traitCollection");
        if (!tc || !calls.lookup(tc, "userInterfaceStyle")) return 0;
        const uint64_t uiStyle = calls.callCount(tc, "userInterfaceStyle");
        if (uiStyle == 2) return 1; // Dark UI -> lightContent (#FFFFFF)
        if (uiStyle == 1) return 3; // Light UI -> darkContent (#000000)
        return 0;
    };

    int32_t hidden = plistHidden ? 1 : 0;
    int32_t style = plistStyle;

    if (vcBased && rootController) {
        void *hiddenVC = findLeafVC(rootController, "childViewControllerForStatusBarHidden");
        if (hiddenVC && calls.lookup(hiddenVC, "prefersStatusBarHidden")) {
            hidden = (calls.callCount(hiddenVC, "prefersStatusBarHidden") & 0xFF) != 0 ? 1 : 0;
        }
        void *styleVC = findLeafVC(rootController, "childViewControllerForStatusBarStyle");
        if (styleVC && calls.lookup(styleVC, "preferredStatusBarStyle")) {
            const uint64_t s = calls.callCount(styleVC, "preferredStatusBarStyle");
            style = (s == 1 || s == 3) ? static_cast<int32_t>(s) : 0;
        }
        if (style == 0) {
            style = resolveTraitStyle(styleVC);
            if (style == 0) style = resolveTraitStyle(window);
        }
    } else {
        void *appCls = calls.getClass("UIApplication");
        void *app = appCls ? calls.callObject(appCls, "sharedApplication") : nullptr;
        if (app) {
            if (calls.lookup(app, "isStatusBarHidden")) {
                const bool appHidden = (calls.callCount(app, "isStatusBarHidden") & 0xFF) != 0;
                hidden = (appHidden || plistHidden) ? 1 : 0;
            }
            if (calls.lookup(app, "statusBarStyle")) {
                const uint64_t s = calls.callCount(app, "statusBarStyle");
                if (s == 1 || s == 3) {
                    style = static_cast<int32_t>(s);
                } else if (s == 2) {
                    style = 1; // legacy UIStatusBarStyleBlackOpaque
                }
            }
        }
        if (style == 0) {
            style = resolveTraitStyle(window);
        }
    }

    const int32_t prevHidden = session.statusBarHidden.exchange(hidden, std::memory_order_relaxed);
    const int32_t prevStyle = session.statusBarStyle.exchange(style, std::memory_order_relaxed);
    if (prevHidden != hidden || prevStyle != style) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "StatusBar guest=%{public}llu hidden=%{public}d style=%{public}d vcBased=%{public}d plistHidden=%{public}d",
            (unsigned long long)session.logicalPid, hidden, style, vcBased ? 1 : 0, plistHidden ? 1 : 0);
    }

    // Resolve UIInterfaceOrientationMask (bit 1=Portrait, 2=PortraitUpsideDown,
    // 3=LandscapeRight, 4=LandscapeLeft) from Info.plist, UIApplication, and active VC.
    int32_t plistOrient = 0;
    if (void *orients = infoValue("UISupportedInterfaceOrientations")) {
        if (calls.lookup(orients, "count") && calls.lookup(orients, "objectAtIndex:")) {
            const uint64_t n = calls.callCount(orients, "count");
            for (uint64_t i = 0; i < n && i < 8; ++i) {
                void *item = calls.callObjects(orients, "objectAtIndex:", reinterpret_cast<void *>(i));
                if (!item || !calls.lookup(item, "UTF8String")) continue;
                const char *s = reinterpret_cast<const char *>(calls.callObject(item, "UTF8String"));
                if (!s) continue;
                if (std::strcmp(s, "UIInterfaceOrientationPortrait") == 0) plistOrient |= (1 << 1);
                else if (std::strcmp(s, "UIInterfaceOrientationPortraitUpsideDown") == 0) plistOrient |= (1 << 2);
                else if (std::strcmp(s, "UIInterfaceOrientationLandscapeRight") == 0) plistOrient |= (1 << 3);
                else if (std::strcmp(s, "UIInterfaceOrientationLandscapeLeft") == 0) plistOrient |= (1 << 4);
            }
        }
    }
    int32_t appOrient = 0;
    void *appClsOrient = calls.getClass("UIApplication");
    void *appOrientObj = appClsOrient ? calls.callObject(appClsOrient, "sharedApplication") : nullptr;
    if (appOrientObj && window && calls.lookup(appOrientObj, "supportedInterfaceOrientationsForWindow:")) {
        appOrient = static_cast<int32_t>(
            reinterpret_cast<uint64_t (*)(void *, void *, void *)>(
                calls.lookup(appOrientObj, "supportedInterfaceOrientationsForWindow:"))(
                appOrientObj, calls.selector("supportedInterfaceOrientationsForWindow:"), window) & 0x1E);
    }
    int32_t vcOrient = 0;
    if (rootController) {
        void *leafVC = findLeafVC(rootController, "topViewController");
        if (leafVC && calls.lookup(leafVC, "supportedInterfaceOrientations")) {
            vcOrient = static_cast<int32_t>(calls.callCount(leafVC, "supportedInterfaceOrientations") & 0x1E);
        }
    }
    int32_t orientMask = appOrient ? appOrient : plistOrient;
    if (vcOrient) {
        orientMask = orientMask ? ((orientMask & vcOrient) ? (orientMask & vcOrient) : vcOrient) : vcOrient;
    }
    if (orientMask != 0) {
        const int32_t prevOrient = session.orientationMask.exchange(orientMask, std::memory_order_relaxed);
        if (prevOrient != orientMask) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Orientation guest=%{public}llu mask=0x%{public}x (plist=0x%{public}x app=0x%{public}x vc=0x%{public}x)",
                (unsigned long long)session.logicalPid, orientMask, plistOrient, appOrient, vcOrient);
        }
    }
}

bool GuestSceneCalls::RefreshEstablishedWindow()
{
    MarkSamplerProgress();
    auto &session = CurrentSession();
    void *window = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    if (!window || guestWorker || session.stopRequested.load(std::memory_order_acquire)) return false;
    uint32_t width = 0, height = 0;
    {
        std::lock_guard<std::mutex> lock(session.surface->mutex);
        if (!session.surface->visible || !session.surface->window) return true;
        width = session.surface->width; height = session.surface->height;
    }
    constexpr uint64_t maxPixels = (64ULL * 1024 * 1024) / 4;
    if (!width || !height || uint64_t(width) * height > maxPixels) return false;
    const double scale = hm_process_display_scale(session.g_activeProcess);
    if (!std::isfinite(scale) || scale <= 0) return false;
    const double logicalWidth = width / scale, logicalHeight = height / scale;
    struct InspectionScope {
        bool previous;
        ~InspectionScope() { inspectingUiSnapshot = previous; }
    } inspection {inspectingUiSnapshot};
    inspectingUiSnapshot = true;
    struct Pool {
        GuestSceneCalls &calls;
        void *object;
        ~Pool() { if (object) calls.callObject(object, "drain"); }
    } pool {*this, callObject(callObject(getClass("NSAutoreleasePool"), "alloc"), "init")};
    if (!pool.object) return false;
    ScenePerformanceScope performance(session);
    const auto updateLayer = [&](void *target, bool layout) {
        if (!target) return;
        const char *method = layout ? "layoutIfNeeded" : "displayIfNeeded";
        auto &frame = performance.frame;
        if (!frame.id) {
            callObject(target, method);
            return;
        }
        const auto start = RenderPerformanceNow();
        callObject(target, method);
        const auto elapsed = RenderPerformanceNow() - start;
        if (layout) {
            ++frame.layoutCount;
            frame.layoutNs += elapsed;
        } else {
            ++frame.displayCount;
            frame.displayNs += elapsed;
        }
    };
    RenderPerformancePhase prep("prepare");
    void *controller = callObject(window, "rootViewController");
    {
        const uint64_t paintsSoFar = session.scenePaints.load(std::memory_order_relaxed);
        if (session.statusBarHidden.load(std::memory_order_relaxed) < 0 ||
            paintsSoFar < 4 || (paintsSoFar % 15) == 0) {
            UpdateGuestStatusBar(*this, session, window, controller);
        }
    }
    void *view = controller ? callObject(controller, "view") : nullptr;
    void *windowLayer = callObject(window, "layer");
    void *viewLayer = view ? callObject(view, "layer") : nullptr;
    // Keep CARenderer attached to window.layer (UIWindowLayer) so UIKit's
    // ___windowForView resolves window != nil for dynamically inserted subviews.
    void *layer = windowLayer ? windowLayer : viewLayer;
    if (!layer) return false;
    // Temporarily composite visible overlay UIWindows (e.g. DLAVAlertView's
    // _alertWindow, SWActionSheetWindow, or alert-level windows) and active
    // inputAccessoryView (e.g. Filza's NewFolder bar docked above the keyboard)
    // on top of the main window layer during walk + flush + CARenderer render,
    // then restore immediately afterward.
    struct ScopedOverlayWindows {
        struct ReparentedSublayer {
            void *layer = nullptr;
            void *origSuper = nullptr;
        };
        GuestSceneCalls &calls;
        std::vector<void *> attachedLayers;
        std::vector<ReparentedSublayer> textEffectsSublayers;
        void *accLayer = nullptr;
        void *accOrigSuper = nullptr;
        hm::graphics::CGPoint accOrigPos {};
        bool accRestoredPos = false;
        ScopedOverlayWindows(GuestSceneCalls &c, void *mainWin, void *mainLayer) : calls(c) {
            void *appCls = calls.getClass("UIApplication");
            void *app = appCls ? calls.callObject(appCls, "sharedApplication") : nullptr;
            void *scene = calls.lookup(mainWin, "windowScene") ? calls.callObject(mainWin, "windowScene") : nullptr;
            std::vector<void *> candidates;
            auto collect = [&](void *list) {
                const unsigned long cnt = list ? calls.callCount(list, "count") : 0;
                for (unsigned long i = 0; i < cnt; ++i) {
                    void *w = calls.callObjects(list, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (!w || w == mainWin) continue;
                    bool dup = false;
                    for (void *existing : candidates) if (existing == w) { dup = true; break; }
                    if (!dup) candidates.push_back(w);
                }
            };
            if (scene && calls.lookup(scene, "_allWindowsIncludingInternalWindows:onlyVisibleWindows:")) {
                using AllWinsFn = void *(*)(void *, void *, bool, bool);
                collect(reinterpret_cast<AllWinsFn>(calls.lookup(scene, "_allWindowsIncludingInternalWindows:onlyVisibleWindows:"))(
                    scene, calls.selector("_allWindowsIncludingInternalWindows:onlyVisibleWindows:"), true, true));
            }
            if (void *winCls = calls.getClass("UIWindow")) {
                if (void *imp = calls.lookup(winCls, "allWindowsIncludingInternalWindows:onlyVisibleWindows:")) {
                    using AllWinsFn = void *(*)(void *, void *, bool, bool);
                    collect(reinterpret_cast<AllWinsFn>(imp)(
                        winCls, calls.selector("allWindowsIncludingInternalWindows:onlyVisibleWindows:"), true, true));
                }
            }
            if (scene && calls.lookup(scene, "windows")) collect(calls.callObject(scene, "windows"));
            if (app && calls.lookup(app, "windows")) collect(calls.callObject(app, "windows"));
            if (app && calls.lookup(app, "keyWindow")) {
                if (void *kw = calls.callObject(app, "keyWindow")) {
                    if (kw != mainWin) {
                        bool dup = false;
                        for (void *existing : candidates) if (existing == kw) { dup = true; break; }
                        if (!dup) candidates.push_back(kw);
                    }
                }
            }
            using FloatFn = double (*)(void *, void *);
            using GetRect = hm::graphics::CGRect (*)(void *, void *);
            using GetPoint = hm::graphics::CGPoint (*)(void *, void *);
            using SetPoint = void (*)(void *, void *, hm::graphics::CGPoint);

            // Check for an active inputAccessoryView (e.g. Filza's NewFolder bar
            // attached to a 0x0 UITextField) when UITextEffectsWindow is active.
            void *textEffectsWin = nullptr;
            for (void *cw : candidates) {
                const char *cwCls = calls.getClassName(calls.getObjectClass(cw));
                if (cwCls && std::strstr(cwCls, "TextEffects") != nullptr &&
                        (!calls.lookup(cw, "isHidden") || !calls.callCount(cw, "isHidden"))) {
                    textEffectsWin = cw;
                    break;
                }
            }
            if (textEffectsWin) {
                void *firstResp = calls.lookup(mainWin, "firstResponder")
                    ? calls.callObject(mainWin, "firstResponder") : nullptr;
                if (!firstResp && calls.lookup(textEffectsWin, "firstResponder")) {
                    firstResp = calls.callObject(textEffectsWin, "firstResponder");
                }
                void *accView = (firstResp && calls.lookup(firstResp, "inputAccessoryView"))
                    ? calls.callObject(firstResp, "inputAccessoryView") : nullptr;
                if (!accView && firstResp && calls.lookup(firstResp, "superview")) {
                    void *cur = firstResp;
                    for (int d = 0; cur && d < 12; ++d) {
                        void *sv = calls.callObject(cur, "superview");
                        if (!sv) break;
                        const char *svCls = calls.getClassName(calls.getObjectClass(sv));
                        if (svCls && std::strstr(svCls, "UIInputSetHostView") != nullptr) {
                            accView = cur;
                            break;
                        }
                        cur = sv;
                    }
                }
                if (accView && (!calls.lookup(accView, "isHidden") || !calls.callCount(accView, "isHidden"))) {
                    if (calls.lookup(accView, "layoutIfNeeded")) calls.callObject(accView, "layoutIfNeeded");
                    void *al = calls.callObject(accView, "layer");
                    const auto getB = al ? reinterpret_cast<GetRect>(calls.lookup(al, "bounds")) : nullptr;
                    const auto ab = getB ? getB(al, calls.selector("bounds")) : hm::graphics::CGRect{};
                    const auto getMB = reinterpret_cast<GetRect>(calls.lookup(mainLayer, "bounds"));
                    const auto mb = getMB ? getMB(mainLayer, calls.selector("bounds")) : hm::graphics::CGRect{};
                    if (al && ab.size.width > 10.0 && ab.size.height > 10.0 && mb.size.height > 100.0) {
                        accLayer = al;
                        calls.callObject(accLayer, "retain");
                        accOrigSuper = calls.callObject(al, "superlayer");
                        if (accOrigSuper) calls.callObject(accOrigSuper, "retain");
                        const auto getPos = reinterpret_cast<GetPoint>(calls.lookup(al, "position"));
                        if (getPos) {
                            accOrigPos = getPos(al, calls.selector("position"));
                            accRestoredPos = true;
                        }
                        WithoutLayerActions actions(calls);
                        if (accOrigSuper) calls.callObject(al, "removeFromSuperlayer");
                        calls.callObjects(mainLayer, "addSublayer:", al);
                        // Dock inputAccessoryView right above the HarmonyOS keyboard (~315pt).
                        const double kbHeightPt = 315.0;
                        const double targetY = std::max(100.0 + ab.size.height * 0.5,
                            mb.size.height - kbHeightPt - ab.size.height * 0.5);
                        if (const auto setPos = reinterpret_cast<SetPoint>(calls.lookup(al, "setPosition:"))) {
                            setPos(al, calls.selector("setPosition:"), {mb.size.width * 0.5, targetY});
                        }
                        static std::atomic<unsigned> accLogs {0};
                        if (accLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                            const char *aCls = calls.getClassName(calls.getObjectClass(accView));
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Compositing inputAccessoryView=%{public}p cls=%{public}s size=%.0fx%.0f y=%.0f",
                                accView, aCls ? aCls : "?", ab.size.width, ab.size.height, targetY);
                        }
                    }
                }
                // Composite non-keyboard overlay subviews hosted inside UITextEffectsWindow
                // (e.g. _UIContextMenuContainerView, UIDragInteraction / SBIconView lift platters,
                // _UIPortalView previews, UIPopover views) while skipping iOS software keyboard
                // containers (UIInputSetContainerView / UIKeyboard*).
                if (void *teSubs = calls.callObject(textEffectsWin, "subviews")) {
                    const unsigned long teCnt = calls.callCount(teSubs, "count");
                    WithoutLayerActions actions(calls);
                    for (unsigned long ti = 0; ti < teCnt; ++ti) {
                        void *sv = calls.callObjects(teSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(ti));
                        if (!sv || sv == accView) continue;
                        if (calls.lookup(sv, "isHidden") && calls.callCount(sv, "isHidden")) continue;
                        if (calls.lookup(sv, "alpha")) {
                            const double a = reinterpret_cast<FloatFn>(calls.lookup(sv, "alpha"))(sv, calls.selector("alpha"));
                            if (a < 0.01) continue;
                        }
                        const char *svCls = calls.getClassName(calls.getObjectClass(sv));
                        if (svCls && (std::strstr(svCls, "InputSet") != nullptr ||
                                std::strstr(svCls, "Keyboard") != nullptr ||
                                std::strstr(svCls, "EditingOverlay") != nullptr ||
                                std::strstr(svCls, "RemoteInput") != nullptr)) {
                            continue;
                        }
                        if (calls.lookup(sv, "layoutIfNeeded")) calls.callObject(sv, "layoutIfNeeded");
                        void *sl = calls.callObject(sv, "layer");
                        if (!sl || sl == mainLayer || sl == accLayer) continue;
                        const auto getB = reinterpret_cast<GetRect>(calls.lookup(sl, "bounds"));
                        const auto sb = getB ? getB(sl, calls.selector("bounds")) : hm::graphics::CGRect{};
                        if (sb.size.width < 1.0 || sb.size.height < 1.0) continue;
                        void *origSuper = calls.callObject(sl, "superlayer");
                        if (origSuper == mainLayer) continue;
                        calls.callObject(sl, "retain");
                        if (origSuper) calls.callObject(origSuper, "retain");
                        if (origSuper) calls.callObject(sl, "removeFromSuperlayer");
                        calls.callObjects(mainLayer, "addSublayer:", sl);
                        textEffectsSublayers.push_back({sl, origSuper});
                        static std::atomic<unsigned> teOvLogs {0};
                        if (teOvLogs.fetch_add(1, std::memory_order_relaxed) < 12) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Compositing TextEffects overlay subview=%{public}p cls=%{public}s bounds=%.0fx%.0f",
                                sv, svCls ? svCls : "?", sb.size.width, sb.size.height);
                        }
                    }
                }
            }
            if (candidates.empty()) return;
            std::vector<std::pair<double, void *>> visibleOverlays;
            for (void *w : candidates) {
                if (calls.lookup(w, "isHidden") && calls.callCount(w, "isHidden")) continue;
                const char *wCls = calls.getClassName(calls.getObjectClass(w));
                if (wCls && (std::strstr(wCls, "Keyboard") != nullptr ||
                        std::strstr(wCls, "TextEffects") != nullptr ||
                        std::strstr(wCls, "Snapshot") != nullptr ||
                        std::strstr(wCls, "StatusBar") != nullptr)) {
                    continue;
                }
                if (calls.lookup(w, "alpha")) {
                    const double a = reinterpret_cast<FloatFn>(calls.lookup(w, "alpha"))(w, calls.selector("alpha"));
                    if (a < 0.01) continue;
                }
                void *wLayer = calls.callObject(w, "layer");
                if (!wLayer || wLayer == mainLayer) continue;
                if (calls.callObject(wLayer, "superlayer") != nullptr) continue;
                const auto getB = reinterpret_cast<GetRect>(calls.lookup(wLayer, "bounds"));
                const auto wb = getB ? getB(wLayer, calls.selector("bounds")) : hm::graphics::CGRect{};
                if (wb.size.width < 1.0 || wb.size.height < 1.0) continue;
                double lvl = 0.0;
                if (calls.lookup(w, "windowLevel")) {
                    lvl = reinterpret_cast<FloatFn>(calls.lookup(w, "windowLevel"))(w, calls.selector("windowLevel"));
                }
                visibleOverlays.push_back({lvl, w});
            }
            if (visibleOverlays.empty()) return;
            std::stable_sort(visibleOverlays.begin(), visibleOverlays.end(),
                [](const auto &a, const auto &b) { return a.first < b.first; });
            WithoutLayerActions actions(calls);
            for (const auto &[lvl, w] : visibleOverlays) {
                if (calls.lookup(w, "layoutIfNeeded")) calls.callObject(w, "layoutIfNeeded");
                void *wLayer = calls.callObject(w, "layer");
                if (!wLayer || calls.callObject(wLayer, "superlayer") != nullptr) continue;
                calls.callObject(wLayer, "retain");
                calls.callObjects(mainLayer, "addSublayer:", wLayer);
                attachedLayers.push_back(wLayer);
                static std::atomic<unsigned> ovLogs {0};
                if (ovLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                    const char *wCls = calls.getClassName(calls.getObjectClass(w));
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Compositing overlay window=%{public}p class=%{public}s level=%.1f",
                        w, wCls ? wCls : "?", lvl);
                }
            }
        }
        ~ScopedOverlayWindows() {
            if (attachedLayers.empty() && textEffectsSublayers.empty() && !accLayer) return;
            WithoutLayerActions actions(calls);
            for (void *wLayer : attachedLayers) {
                calls.callObject(wLayer, "removeFromSuperlayer");
                calls.callObject(wLayer, "release");
            }
            for (const auto &entry : textEffectsSublayers) {
                calls.callObject(entry.layer, "removeFromSuperlayer");
                if (entry.origSuper) {
                    calls.callObjects(entry.origSuper, "addSublayer:", entry.layer);
                    calls.callObject(entry.origSuper, "release");
                }
                calls.callObject(entry.layer, "release");
            }
            if (accLayer) {
                calls.callObject(accLayer, "removeFromSuperlayer");
                if (accRestoredPos) {
                    using SetPoint = void (*)(void *, void *, hm::graphics::CGPoint);
                    if (const auto setPos = reinterpret_cast<SetPoint>(calls.lookup(accLayer, "setPosition:"))) {
                        setPos(accLayer, calls.selector("setPosition:"), accOrigPos);
                    }
                }
                if (accOrigSuper) {
                    calls.callObjects(accOrigSuper, "addSublayer:", accLayer);
                    calls.callObject(accOrigSuper, "release");
                }
                calls.callObject(accLayer, "release");
            }
        }
    } overlayWindows(*this, window, layer);
    // When a full-screen CAMetalLayer (e.g. Unity / Flutter) is active, modal
    // UIKit presentations (UIAlertController, consent sheets, overlay windows)
    // must temporarily disable the direct-VkSwapchain shortcut so CARenderer
    // composites both the Metal background and the UIKit overlay together.
    bool hasUiOverlay = !overlayWindows.attachedLayers.empty() || !overlayWindows.textEffectsSublayers.empty() || overlayWindows.accLayer != nullptr;
    const char *overlayReason = !overlayWindows.attachedLayers.empty()
        ? "overlayWindow"
        : (!overlayWindows.textEffectsSublayers.empty()
            ? "textEffectsOverlay"
            : (overlayWindows.accLayer ? "inputAccessory" : "none"));
    if (!hasUiOverlay && controller) {
        auto hasPresentedVc = [&](auto &selfRef, void *vc, int depth) -> bool {
            if (!vc || depth > 4) return false;
            if (lookup(vc, "presentedViewController")) {
                if (void *pvc = callObject(vc, "presentedViewController")) {
                    overlayReason = getClassName(getObjectClass(pvc));
                    return true;
                }
            }
            if (lookup(vc, "childViewControllers")) {
                void *children = callObject(vc, "childViewControllers");
                const unsigned long cnt = children ? callCount(children, "count") : 0;
                for (unsigned long i = 0; i < cnt && i < 12; ++i) {
                    void *child = callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (selfRef(selfRef, child, depth + 1)) return true;
                }
            }
            return false;
        };
        hasUiOverlay = hasPresentedVc(hasPresentedVc, controller, 0);
    }
    if (!hasUiOverlay && lookup(window, "subviews")) {
        void *subs = callObject(window, "subviews");
        const unsigned long cnt = subs ? callCount(subs, "count") : 0;
        using FloatFn = double (*)(void *, void *);
        for (unsigned long i = 0; i < cnt && i < 16; ++i) {
            void *sub = callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
            if (!sub) continue;
            const char *subCls = getClassName(getObjectClass(sub));
            if (!subCls || std::strstr(subCls, "Alert") == nullptr) continue;
            if (lookup(sub, "isHidden") && callCount(sub, "isHidden")) continue;
            if (lookup(sub, "alpha")) {
                const double a = reinterpret_cast<FloatFn>(lookup(sub, "alpha"))(sub, selector("alpha"));
                if (a < 0.01) continue;
            }
            hasUiOverlay = true;
            overlayReason = subCls;
            break;
        }
    }
    const bool prevUiOverlay =
        session.metalDirectBlockedByUiOverlay.exchange(hasUiOverlay, std::memory_order_acq_rel);
    if (hasUiOverlay) {
        session.lastMetalDirectPresentNs.store(0, std::memory_order_release);
    }
    if (hasUiOverlay != prevUiOverlay) {
        session.guestSurfaceNeedsPresent.store(true, std::memory_order_release);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Metal direct-VkSwapchain UI overlay active=%{public}d reason=%{public}s",
            hasUiOverlay ? 1 : 0, overlayReason ? overlayReason : "none");
    }
    const bool geometryChanged = session.guestSurfaceGeometryChanged.exchange(false, std::memory_order_acq_rel);
    const bool forcePresent = geometryChanged || (hasUiOverlay != prevUiOverlay) ||
        session.guestSurfaceNeedsPresent.load(std::memory_order_acquire);
    if (geometryChanged) {
        ReapplyGuestSafeArea(*this, controller);
        const auto assign = [&](void *object, const char *name) {
            void *implementation = lookup(object, name);
            if (implementation) {
                using SetRect = void (*)(void *, void *, double, double, double, double);
                reinterpret_cast<SetRect>(implementation)(object, selector(name), 0, 0, logicalWidth, logicalHeight);
            }
        };
        assign(window, "setFrame:"); assign(window, "setBounds:");
        if (view) { assign(view, "setFrame:"); assign(view, "setBounds:"); }
        assign(layer, "setFrame:"); assign(layer, "setBounds:");
        if (viewLayer && viewLayer != layer) {
            assign(viewLayer, "setFrame:"); assign(viewLayer, "setBounds:");
        }
        // Propagate rotation/surface resize to embedded CAEAGLLayer/CAMetalLayer
        // subviews (e.g. Cocos2d-x CCEAGLView) that were created before the host
        // window rotated to landscape.
        void *eaglLayerCls = getClass("CAEAGLLayer");
        void *metalLayerCls = getClass("CAMetalLayer");
        auto resizeRenderSubviews = [&](auto &selfRef, void *parent, int depth) -> void {
            if (!parent || depth > 3) return;
            void *subs = callObject(parent, "subviews");
            if (!subs) return;
            const size_t n = callCount(subs, "count");
            for (size_t i = 0; i < n && i < 16; ++i) {
                void *sub = callObjects(subs, "objectAtIndex:", reinterpret_cast<void *>(i));
                if (!sub) continue;
                void *subLayer = callObject(sub, "layer");
                const bool isRenderLayer = subLayer && (
                    (eaglLayerCls && callObjects(subLayer, "isKindOfClass:", eaglLayerCls) != nullptr) ||
                    (metalLayerCls && callObjects(subLayer, "isKindOfClass:", metalLayerCls) != nullptr));
                if (isRenderLayer) {
                    assign(sub, "setFrame:");
                    assign(sub, "setBounds:");
                    assign(subLayer, "setFrame:");
                    assign(subLayer, "setBounds:");
                    callObject(sub, "setNeedsLayout");
                    callObject(sub, "layoutIfNeeded");
                }
                selfRef(selfRef, sub, depth + 1);
            }
        };
        resizeRenderSubviews(resizeRenderSubviews, window, 0);
        callObject(window, "setNeedsLayout");
        callObject(view, "setNeedsLayout");
        callObject(window, "layoutIfNeeded");
        if (view) callObject(view, "layoutIfNeeded");
    }
    if (geometryChanged) updateLayer(window, true);
    updateLayer(view, true);
    EnsureWebKitBridgeInstalled(*this);
    EnsureJsvmBridgeInstalled(*this);
    EnsureKitBridgesInstalled(*this);
    SyncWebViewGeometries(session, *this, window);
    // A guest tap may have mutated SwiftUI state through a control callback.
    // Drag the changed host view and its SwiftUI children through layout once,
    // otherwise the layer snapshot replays the pre-tap display list.
    const bool postInput = session.guestTapCompleted.exchange(false, std::memory_order_acq_rel);
    static thread_local std::chrono::steady_clock::time_point postInputLayoutUntil {};
    static thread_local bool postCompletionLayoutPending = false;
    const auto layoutNow = std::chrono::steady_clock::now();
    if (postInput) {
        // SwiftUI _UIHostingView drives in-process color/property animations
        // through layoutSubviews. A frame-count window (e.g. 8 frames) shrinks
        // to ~88ms at 90Hz and freezes 350ms animations halfway; use a wall-clock
        // window (600ms) so animations always run smoothly to completion at any FPS.
        postInputLayoutUntil = layoutNow + std::chrono::milliseconds(600);
    }
    const bool layoutWindowActive = layoutNow < postInputLayoutUntil;
    const bool ranPostCompletionLayout = postCompletionLayoutPending && layoutWindowActive && controller != nullptr;
    if (layoutWindowActive && controller) {
        if (postInput) {
            PrepareNavigationObservation(*this, window);
        }
        // NavigationStack can finish its controller transition while its
        // newly selected content and navigation bar retain their pre-input
        // layout. Bring those views up to date before inspecting their layer
        // trees. Do not invalidate every backing store here: that discards
        // the already-rendered content needed by an in-flight transition.
        callObject(view, "setNeedsLayout");
        const auto layoutNavigation = [&](auto &self, void *current, unsigned depth) -> void {
            if (!current || depth > 8) return;
            void *children = callObject(current, "childViewControllers");
            const auto childCount = children ? callCount(children, "count") : 0;
            void *bar = lookup(current, "navigationBar") ? callObject(current, "navigationBar") : nullptr;
            for (unsigned long index = 0; index < childCount; ++index) {
                void *child = callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index));
                void *childView = child ? callObject(child, "view") : nullptr;
                callObject(childView, "setNeedsLayout");
                updateLayer(childView, true);
                self(self, child, depth + 1);
            }
            if (bar) {
                callObject(bar, "setNeedsLayout");
                updateLayer(bar, true);
            }
        };
        layoutNavigation(layoutNavigation, controller, 0);
        updateLayer(window, true);
        updateLayer(view, true);
        static std::atomic<unsigned> postTapLogs {0};
        if (postInput || postTapLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Post-tap layout guest=%{public}llu",
                (unsigned long long)session.logicalPid);
        }
    } else if (postCompletionLayoutPending) {
        postCompletionLayoutPending = false;
    }
    const bool rootBackgroundChanged = RefreshOpaqueRootBackground(*this, viewLayer ? viewLayer : layer);
    prep.finish();
    // ---- CG-direct fast path (opt-in: HM_CA_CG_DIRECT=1) -------------
    // Rasterizes the whole layer tree once into a CGBitmapContext instead
    // of walking per-layer, letting CARenderer encode the tree, reading the
    // GPU target back and flushing a CATransaction. That chain measured
    // 45-80 (carender) + 25-30 (getBytes) + 18-39ms (flush) per frame on
    // the guest main thread. CoreGraphics produces the pixels directly.
    // Default OFF: enabling this path on the toggle guest ended in
    // "dyld-returned-unexpectedly" at first frame (renderInContext without
    // a CA transaction context unsettles the guest). Kept for future work
    // behind an explicit opt-in so the shipping path stays the verified
    // CARenderer route.
    static const bool cgDirect = [] {
        const char *flag = getenv("HM_CA_CG_DIRECT");
        return flag && flag[0] == '1';
    }();
    if (cgDirect) {
        auto &raster = session.renderer->backingRaster;
        if (!raster.attempted) {
            raster.attempted = true;
            using Dlsym = void *(*)(void *, const char *);
            const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            if (dlsym) {
                const auto symbol = [&](const char *name) {
                    return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name);
                };
                raster.createColorSpace = reinterpret_cast<decltype(raster.createColorSpace)>(symbol("CGColorSpaceCreateDeviceRGB"));
                raster.createContext = reinterpret_cast<decltype(raster.createContext)>(symbol("CGBitmapContextCreate"));
                raster.data = reinterpret_cast<decltype(raster.data)>(symbol("CGBitmapContextGetData"));
                raster.scale = reinterpret_cast<decltype(raster.scale)>(symbol("CGContextScaleCTM"));
                raster.save = reinterpret_cast<decltype(raster.save)>(symbol("CGContextSaveGState"));
                raster.restore = reinterpret_cast<decltype(raster.restore)>(symbol("CGContextRestoreGState"));
                raster.release = reinterpret_cast<decltype(raster.release)>(symbol("CGContextRelease"));
                raster.ready = raster.createColorSpace && raster.createContext && raster.data &&
                    raster.scale && raster.save && raster.restore;
                if (!raster.colorSpace) raster.colorSpace = raster.createColorSpace();
            }
        }
        static thread_local uint64_t directCacheBase = 0;
        static thread_local void *directContext = nullptr;
        static thread_local size_t directWidth = 0, directHeight = 0;
        if (directCacheBase != session.g_guestBegin) {
            directCacheBase = session.g_guestBegin;
            directContext = nullptr;
            directWidth = 0;
            directHeight = 0;
        }
        if (raster.ready && raster.colorSpace) {
            if (!directContext || directWidth != width || directHeight != height) {
                if (directContext && raster.release) raster.release(directContext);
                directContext = raster.createContext(nullptr, width, height, 8, width * 4,
                    raster.colorSpace, 0x4001);
                directWidth = width; directHeight = height;
            }
            const auto cgStart = std::chrono::steady_clock::now();
            bool cgOk = false;
            if (directContext) {
                const size_t size = static_cast<size_t>(width) * height * 4;
                auto *data = static_cast<uint8_t *>(raster.data(directContext));
                if (data) std::memset(data, 0, size);
                raster.save(directContext);
                raster.scale(directContext, width / logicalWidth, height / logicalHeight);
                const auto layerStart = std::chrono::steady_clock::now();
                callObjects(layer, "renderInContext:", directContext);
                const auto layerDone = std::chrono::steady_clock::now();
                raster.restore(directContext);
                session.sceneFramePixels.resize(size);
                if (data) {
                    std::memcpy(session.sceneFramePixels.data(), data, size);
                    cgOk = hm_rgba_to_bgra_bottom_up(session.sceneFramePixels.data(), size,
                        width, height, width * 4);
                }
                if (cgOk) {
                    const auto presented = hm_harmony_surface_present_layer_snapshot(
                        session.sceneFramePixels.data(), size, width, height, width * 4);
                    const auto cgDone = std::chrono::steady_clock::now();
                    using Ms = std::chrono::duration<double, std::milli>;
                    const auto paints = session.scenePaints.load(std::memory_order_relaxed) + 1;
                    static unsigned cgLogs = 0;
                    if (cgLogs < 12 || (paints & 0xF) == 2) {
                        ++cgLogs;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                            "CG direct guest=%{public}llu paint=%{public}llu renderInContext=%{public}.1fms total=%{public}.1fms success=%{public}d",
                            (unsigned long long)session.logicalPid, (unsigned long long)paints,
                            Ms(layerDone - layerStart).count(), Ms(cgDone - cgStart).count(),
                            presented.success ? 1 : 0);
                    }
                    if (presented.success) {
                        session.scenePaints.fetch_add(1, std::memory_order_relaxed);
                        return true;
                    }
                }
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                "CG direct path failed guest=%{public}llu; falling back to CARenderer",
                (unsigned long long)session.logicalPid);
        }
    }
    // ---- end CG-direct fast path ------------------------------------

    // Walk skip: when the previous pass found nothing dirty and nothing
    // has requested a repaint since (no tap in flight, no post-tap
    // countdown, no geometry change, no external frame request), the layer
    // tree cannot have changed on its own — skip the 20-34ms walk too.
    static const bool walkSkipDisabled = [] {
        const char *flag = getenv("HM_CA_NO_WALK_SKIP");
        return flag && flag[0] == '1';
    }();
    if (!rootBackgroundChanged && !walkSkipDisabled && hm_frame_schedule_skip_walk(session.frameSchedule, postInput,
            forcePresent || session.guestSurfaceGeometryChanged.load(std::memory_order_acquire),
            session.scenePaints.load(std::memory_order_relaxed) > 0)) {
        session.sceneWalkSkips.fetch_add(1, std::memory_order_relaxed);
        {
            static std::atomic<unsigned> skipLogs {0};
            if (skipLogs.fetch_add(1, std::memory_order_relaxed) < 6)
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRefresh",
                    "walk skip: postInput=%{public}d countdown=%{public}u needsFrame=%{public}d geom=%{public}d lastDirty=%{public}d",
                    int(postInput), unsigned(hm_frame_schedule_remaining(session.frameSchedule)),
                    int(session.sceneNeedsFrame.load(std::memory_order_acquire)),
                    int(session.guestSurfaceGeometryChanged.load(std::memory_order_acquire)), 0);
        }
        return true;
    }
    RenderPerformancePhase walk("walk");
    bool backingReady = true;
    const auto paintStageStart = std::chrono::steady_clock::now();
    const bool isHeadless = session.headless.load(std::memory_order_relaxed);
    const bool vkSwapchain = !isHeadless && VulkanSwapchainEnabled() && hm_harmony_surface_is_visible();
    // Dirty-rect collection: physical-pixel rects of layers that moved or
    // re-rasterized this paint. Used by readback/region paths; the zero-copy
    // Vulkan swapchain path presents the full render target and only needs
    // the boolean `anyDirty` signal for frame scheduling.
    std::vector<std::array<uint32_t, 4>> dirtyRects;
    bool anyDirty = false;
    struct FrameRecord {
        std::array<float, 4> rect;
        std::array<float, 2> boundsOrigin;
        uint64_t generation;
        bool moving;
        void *preparedContents;
        void *backgroundColor;
    };
    static thread_local std::unordered_map<void *, FrameRecord> lastWindowFrames;
    static thread_local uint64_t frameGeneration = 0;
    const uint64_t thisGeneration = ++frameGeneration;
    const auto markDirty = [&](float wx, float wy, float w, float h) {
        if (w <= 0 || h <= 0) return;
        anyDirty = true;
        if (vkSwapchain) return;
        const uint32_t x0 = static_cast<uint32_t>(std::max(0.0, std::floor(wx * scale) - 4));
        const uint32_t y0 = static_cast<uint32_t>(std::max(0.0, std::floor(wy * scale) - 4));
        const uint32_t x1 = static_cast<uint32_t>(std::min(static_cast<double>(width), std::ceil((wx + w) * scale) + 4));
        const uint32_t y1 = static_cast<uint32_t>(std::min(static_cast<double>(height), std::ceil((wy + h) * scale) + 4));
        if (x1 <= x0 || y1 <= y0) return;
        dirtyRects.push_back({x0, y0, x1 - x0, y1 - y0});
    };
    // Pre-resolve hot selectors once per frame so displayTree avoids ~1,500
    // per-frame selector-map lookups and repeated object_getClass calls.
    SyncCurrentGuestX18();
    void *const selDelegate = selector("delegate");
    void *const selNeedsDisplay = selector("needsDisplay");
    void *const selNeedsLayout = selector("needsLayout");
    void *const selLayoutIfNeeded = selector("layoutIfNeeded");
    void *const selSublayers = selector("sublayers");
    void *const selCount = selector("count");
    void *const selSubscript = selector("objectAtIndexedSubscript:");
    void *const selFrame = selector("frame");
    void *const selBounds = selector("bounds");
    void *const selAnimationKeys = selector("animationKeys");
    void *const selPresentationModifiers = selector("presentationModifiers");
    void *const selPresentationLayer = selector("presentationLayer");
    void *const selContents = selector("contents");
    void *const selMask = selector("mask");
    ResetAnimHookIfSessionChanged(session.g_guestBegin);
    EnsureLayerAddAnimationHook(*this);
    EnsureWindowMakeKeyAndVisibleHook(*this);
    double animMediaTime = 0.0;
    bool anyActiveFiniteAnimation = false;
    std::vector<ExpiredLayerAnimation> expiredAnimations;
    float sheetOccluderTopY = 0.0f;
    const double displayScale = hm_process_display_scale(session.g_activeProcess);
    void *cachedContinuousCurve = nullptr;
    std::vector<std::pair<void *, void *>> hiddenCellMasks;
    bool hasModernSwitch = false;
    bool anyPresentationModifiers = false;
    static const bool skipDisplayDeferred = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-skip-display", "r");
        if (!file) return true;
        int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file); return parsed ? value == 1 : true;
    }();
    static const bool presentationAlways = [] {
        const char *flag = getenv("HM_CA_ALWAYS_PRESENTATION");
        return flag && flag[0] == '1';
    }();
    const bool trackPerfLayout = performance.frame.id != 0;
    const bool skipLayerLayout = performance.frame.mode == RenderPerformanceMode::skipLayerLayout;
    const bool glassPresentGlobally = hm_ca_glass_has_any();
    bool anyLayerDirtyOrNew = false;
    const auto displayTree = [&](auto &self, void *current, float ox, float oy, float pox, float poy, bool inSwitch, bool inNavBar) -> void {
        if (!current || !backingReady) return;
        void *const layerCls = getObjectClass(current);
        const char *layerClass = layerCls ? getClassName(layerCls) : nullptr;
        if (!layerCls || !layerClass || !layerClass[0]) return;
        if (std::strcmp(layerClass, "CALayerHost") == 0) {
            if (SyncHostedLayerContents(*this, current)) {
                anyDirty = true;
                anyLayerDirtyOrNew = true;
            }
        }
        const auto prevEarlyIt = lastWindowFrames.find(current);
        const bool seenBefore = prevEarlyIt != lastWindowFrames.end();
        void *layerDelegate = nullptr;
        const char *delegateClass = nullptr;
        if (!seenBefore || glassPresentGlobally || hasModernSwitch ||
                std::strcmp(layerClass, "CABackdropLayer") == 0 ||
                std::strcmp(layerClass, "CASDFLayer") == 0) {
            layerDelegate = callObjectFast(current, layerCls, selDelegate);
            delegateClass = layerDelegate ? getClassName(getObjectClass(layerDelegate)) : nullptr;
            inSwitch |= IsModernSwitch(delegateClass);
            inNavBar |= delegateClass && std::strstr(delegateClass, "NavigationBar") != nullptr;
            hasModernSwitch |= inSwitch;
            PrepareCompatibleLayer(*this, current, layerClass, delegateClass);
            if (delegateClass && (std::strcmp(delegateClass, "_UIBackButtonMaskView") == 0 ||
                    std::strstr(delegateClass, "DestOutView") != nullptr)) {
                WithoutLayerActions actions(*this);
                if (callObject(current, "compositingFilter"))
                    callObjects(current, "setCompositingFilter:", nullptr);
                if (!callCount(current, "isHidden"))
                    callObjects(current, "setHidden:", reinterpret_cast<void *>(1));
                using SetFloat = void (*)(void *, void *, float);
                if (const auto setOp = reinterpret_cast<SetFloat>(lookup(current, "setOpacity:")))
                    setOp(current, selector("setOpacity:"), 0.0f);
                if (callObject(current, "backgroundColor"))
                    callObjects(current, "setBackgroundColor:", nullptr);
            }
        }
        // Text retrieval is only used by the rate-limited backing store audit.
        const bool auditThisLayer = session.sceneLayerAudits.load(std::memory_order_relaxed) < 16;
        void *delegate = auditThisLayer ? layerDelegate : nullptr;
        void *text = (auditThisLayer && delegate && lookup(delegate, "text"))
            ? callObject(delegate, "text") : nullptr;
        using NeedsDisplay = bool (*)(void *, void *);
        const auto needs = reinterpret_cast<NeedsDisplay>(lookupClassSelector(layerCls, selNeedsDisplay));
        const bool dirty = needs && needs(current, selNeedsDisplay);
        if (!skipLayerLayout) {
            const auto needsLay = reinterpret_cast<NeedsDisplay>(lookupClassSelector(layerCls, selNeedsLayout));
            if (needsLay && needsLay(current, selNeedsLayout)) {
                if (trackPerfLayout) {
                    updateLayer(current, true);
                } else {
                    callObjectFast(current, layerCls, selLayoutIfNeeded);
                }
            }
        }
        static unsigned drawingLogs = 0;
        if (drawingLogs < 80 && layerClass && std::strstr(layerClass, "CGDrawingLayer")) {
            using GetRect = hm::graphics::CGRect (*)(void *, void *);
            const auto getFrame = reinterpret_cast<GetRect>(lookupClassSelector(layerCls, selFrame));
            const auto frame = getFrame ? getFrame(current, selFrame) : hm::graphics::CGRect{};
            using GetOpacity = float (*)(void *, void *);
            const auto getOpacity = reinterpret_cast<GetOpacity>(lookup(current, "opacity"));
            ++drawingLogs;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosViewTree",
                "drawing layer=%{public}p contents=%{public}p frame=%{public}.1f,%{public}.1f %{public}.1fx%{public}.1f hidden=%{public}lu opacity=%{public}.3f",
                current, callObjectFast(current, layerCls, selContents), frame.origin.x, frame.origin.y,
                frame.size.width, frame.size.height, callCount(current, "isHidden"),
                getOpacity ? getOpacity(current, selector("opacity")) : -1.0f);
        }
        const bool dirtyNow = dirty || (needs && needs(current, selNeedsDisplay));
        if (!seenBefore || dirtyNow) anyLayerDirtyOrNew = true;
        if ((dirtyNow || !skipDisplayDeferred) &&
                performance.frame.mode != RenderPerformanceMode::skipLayerDisplay)
            updateLayer(current, false);
        if (text && session.sceneLayerAudits.fetch_add(1, std::memory_order_relaxed) < 16) {
            using Dlsym = void *(*)(void *, const char *);
            const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            const auto symbol = [&](const char *name) { return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name); };
            const auto typeID = reinterpret_cast<uint64_t (*)(void *)>(symbol("CFGetTypeID"));
            const auto describe = reinterpret_cast<void *(*)(uint64_t)>(symbol("CFCopyTypeIDDescription"));
            const auto release = reinterpret_cast<void (*)(void *)>(symbol("CFRelease"));
            void *contents = callObjectFast(current, layerCls, selContents);
            void *description = contents && typeID && describe ? describe(typeID(contents)) : nullptr;
            const char *kind = description ? reinterpret_cast<const char *>(callObject(description, "UTF8String")) : "nil";
            const char *value = reinterpret_cast<const char *>(callObject(text, "UTF8String"));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Layer text audit guest=%{public}llu dirtyBefore=%{public}d dirtyAfter=%{public}d contents=%{public}s text=%{public}.160s",
                (unsigned long long)session.logicalPid, dirty ? 1 : 0,
                needs && needs(current, selNeedsDisplay) ? 1 : 0, kind ? kind : "unknown", value ? value : "nil");
            if (description && release) release(description);
        }
        void *children = callObjectFast(current, layerCls, selSublayers);
        void *childrenCls = children ? getObjectClass(children) : nullptr;
        const auto count = children ? callCountFast(children, childrenCls, selCount) : 0;
        const auto prevIt = lastWindowFrames.find(current);
        const bool hasPrev = prevIt != lastWindowFrames.end();
        const bool wereMoving = hasPrev && prevIt->second.moving;
        void *prevPreparedContents = hasPrev ? prevIt->second.preparedContents : nullptr;
        void *finalPreparedContents = prevPreparedContents;
        bool didRasterize = false;
        void *prefetchedContents = nullptr;
        bool hasPrefetchedContents = false;
        if (!count) {
            void *leafContents = callObjectFast(current, layerCls, selContents);
            prefetchedContents = leafContents;
            hasPrefetchedContents = true;
            bool needsMatApply = false;
            if (glassPresentGlobally || !seenBefore || dirtyNow) {
                GuestColorMatrix pendingMatCheck {};
                uint64_t pendingHashCheck = 0;
                bool unappliedMatCheck = false;
                needsMatApply = ReadPendingColorMatrix(*this, current, pendingMatCheck, pendingHashCheck, unappliedMatCheck) && unappliedMatCheck;
            }
            const bool isShapeLayer = layerClass && std::strstr(layerClass, "Shape") != nullptr;
            const bool isShapeNeedingRaster = isShapeLayer && lookup(current, "path") && callObject(current, "path") &&
                ((lookup(current, "fillColor") && callObject(current, "fillColor")) ||
                 (lookup(current, "strokeColor") && callObject(current, "strokeColor")) ||
                 GetAssociatedObj(current, &kShapeRasterPathKey) != callObject(current, "path"));
            if (!dirtyNow && !needsMatApply && !isShapeNeedingRaster && leafContents && leafContents == prevPreparedContents) {
                // Already verified/rasterized immutable CGImage from a prior pass.
                finalPreparedContents = leafContents;
            } else {
                if (!layerDelegate) {
                    layerDelegate = callObjectFast(current, layerCls, selDelegate);
                }
                if (!PrepareGuestImageLayer(*this, current, layerDelegate, layerClass, prefetchedContents, hasPrefetchedContents)) {
                    backingReady = false; return;
                }
                if (!RasterizeBackingStore(*this, current, didRasterize, prefetchedContents, hasPrefetchedContents)) {
                    backingReady = false; return;
                }
                if (!didRasterize) {
                    RasterizeShapeLayer(*this, current, didRasterize);
                }
                finalPreparedContents = didRasterize
                    ? callObjectFast(current, layerCls, selContents)
                    : prefetchedContents;
            }
        } else {
            if (!PrepareGuestImageLayer(*this, current, layerDelegate, layerClass, prefetchedContents, hasPrefetchedContents)) {
                backingReady = false; return;
            }
        }
        using GetRect = hm::graphics::CGRect (*)(void *, void *);
        bool trackChanged = false;
        if (inSwitch && count) {
            const auto bounds = reinterpret_cast<GetRect>(lookupClassSelector(layerCls, selBounds));
            if (bounds) trackChanged = RefreshSwitchTrack(*this, current,
                bounds(current, selBounds), width / logicalWidth, thisGeneration);
        }
        // Window-space frame of this layer (parent origin + frame origin)
        // and a movement diff: a layer whose window frame changed dirties
        // its old and new area even when its backing store is unchanged
        // (the switch sprite strip slides by frame origin alone).
        float wx = ox, wy = oy, ww = 0, wh = 0;
        float fx = 0, fy = 0;
        bool haveFrame = false;
        if (const auto frameMethod = reinterpret_cast<GetRect>(lookupClassSelector(layerCls, selFrame))) {
            const auto f = frameMethod(current, selFrame);
            fx = f.origin.x; fy = f.origin.y;
            wx = ox + fx; wy = oy + fy;
            ww = f.size.width; wh = f.size.height;
            haveFrame = std::isfinite(wx) && std::isfinite(wy) && ww > 0 && wh > 0;
        }
        // Container layers (especially UIScrollView) scroll and rubber-band
        // bounce by mutating bounds.origin while leaving frame unchanged.
        float modelBx = 0, modelBy = 0;
        if (count) {
            if (const auto boundsMethod = reinterpret_cast<GetRect>(lookupClassSelector(layerCls, selBounds))) {
                const auto b = boundsMethod(current, selBounds);
                if (std::isfinite(b.origin.x) && std::isfinite(b.origin.y)) {
                    modelBx = b.origin.x;
                    modelBy = b.origin.y;
                }
            }
        }
        // Only allocate a presentationLayer proxy when this layer actually has
        // active animations or non-empty presentationModifiers (or was moving on
        // the prior frame). Note: -[CALayer presentationModifiers] can return an
        // empty NSArray (@[]) when no modifiers are attached, so require count > 0.
        void *modifiers = callObjectFast(current, layerCls, selPresentationModifiers);
        const bool hasModifier = modifiers &&
            callCountFast(modifiers, getObjectClass(modifiers), selCount) > 0;
        if (hasModifier) anyPresentationModifiers = true;
        void *animKeys = callObjectFast(current, layerCls, selAnimationKeys);
        const bool hasAnimation = animKeys &&
            callCountFast(animKeys, getObjectClass(animKeys), selCount) > 0;
        if (hasAnimation) {
            InspectLayerAnimations(*this, current, animKeys, animMediaTime,
                thisGeneration, anyActiveFiniteAnimation, expiredAnimations);
        }
        float px = pox + fx, py = poy + fy, pw = ww, ph = wh;
        float presBx = modelBx, presBy = modelBy;
        bool havePresentation = haveFrame;
        const bool queryPresentation = presentationAlways || hasAnimation || hasModifier || wereMoving;
        bool frameDiffersFromModel = false;
        if (queryPresentation) {
            if (const auto presentation = callObjectFast(current, layerCls, selPresentationLayer)) {
                void *const presCls = getObjectClass(presentation);
                if (const auto pFrameMethod = reinterpret_cast<GetRect>(lookupClassSelector(presCls, selFrame))) {
                    const auto pf = pFrameMethod(presentation, selFrame);
                    const float cx = pox + pf.origin.x, cy = poy + pf.origin.y;
                    if (std::isfinite(cx) && std::isfinite(cy) && pf.size.width > 0 && pf.size.height > 0) {
                        frameDiffersFromModel = std::abs(cx - wx) > 0.5f || std::abs(cy - wy) > 0.5f ||
                            std::abs(pf.size.width - ww) > 0.5f || std::abs(pf.size.height - wh) > 0.5f;
                        px = cx; py = cy; pw = pf.size.width; ph = pf.size.height;
                    }
                }
                if (count) {
                    if (const auto pBoundsMethod = reinterpret_cast<GetRect>(lookupClassSelector(presCls, selBounds))) {
                        const auto pb = pBoundsMethod(presentation, selBounds);
                        if (std::isfinite(pb.origin.x) && std::isfinite(pb.origin.y)) {
                            presBx = pb.origin.x;
                            presBy = pb.origin.y;
                            frameDiffersFromModel |= std::abs(presBx - modelBx) > 0.5f ||
                                std::abs(presBy - modelBy) > 0.5f;
                        }
                    }
                }
            } else {
                havePresentation = false;
            }
        }
        bool moved = false, appeared = false;
        void *curBgColor = callObject(current, "backgroundColor");
        std::array<float, 4> previous {px, py, pw, ph};
        const bool trackable = haveFrame || havePresentation;
        if (trackable) {
            std::array<float, 4> key {px, py, pw, ph};
            std::array<float, 2> boundsKey {presBx, presBy};
            if (hasPrev) {
                moved = std::abs(prevIt->second.rect[0] - px) > 0.5f ||
                    std::abs(prevIt->second.rect[1] - py) > 0.5f ||
                    std::abs(prevIt->second.rect[2] - pw) > 0.5f ||
                    std::abs(prevIt->second.rect[3] - ph) > 0.5f ||
                    std::abs(prevIt->second.boundsOrigin[0] - presBx) > 0.5f ||
                    std::abs(prevIt->second.boundsOrigin[1] - presBy) > 0.5f ||
                    prevIt->second.backgroundColor != curBgColor;
                previous = prevIt->second.rect;
                prevIt->second = {key, boundsKey, thisGeneration, frameDiffersFromModel, finalPreparedContents, curBgColor};
            } else {
                if (lastWindowFrames.size() > 512) lastWindowFrames.clear();
                lastWindowFrames.emplace(current, FrameRecord {key, boundsKey, thisGeneration, frameDiffersFromModel, finalPreparedContents, curBgColor});
                appeared = true;
            }
        }
        session.walkVisited.fetch_add(1, std::memory_order_relaxed);
        if (havePresentation) session.walkPresentation.fetch_add(1, std::memory_order_relaxed);
        if (didRasterize) session.walkRasterized.fetch_add(1, std::memory_order_relaxed);
        if (moved) {
            session.walkMoved.fetch_add(1, std::memory_order_relaxed);
            markDirty(previous[0], previous[1], previous[2], previous[3]);
            markDirty(px, py, pw, ph);
        } else if ((appeared && trackable) || didRasterize || trackChanged) {
            markDirty(px, py, pw, ph);
        }
        if (void *maskLayer = callObjectFast(current, layerCls, selMask); maskLayer && maskLayer != current) {
            void *mCls = getObjectClass(maskLayer);
            void *mDelegate = callObjectFast(maskLayer, mCls, selDelegate);
            const char *mDelegateClass = mDelegate ? getClassName(getObjectClass(mDelegate)) : nullptr;
            void *mContents = callObjectFast(maskLayer, mCls, selContents);
            void *mSubs = callObjectFast(maskLayer, mCls, selSublayers);
            const auto mSubCount = mSubs ? callCountFast(mSubs, getObjectClass(mSubs), selCount) : 0;
            // UISwipeOccurrence attaches a plain rectangular CALayer mask to a
            // swiped UICollectionViewCell (which backs UIView.maskView), and
            // UINavigationBar attaches clipping masks to transition wrappers.
            // Our local CARenderer/Vulkan path drops masked layers to blank, so
            // detach them ONLY across CATransaction flush + CARenderer render,
            // then immediately restore layer.mask before returning to UIKit.
            const bool isPlainRectCellMask = !mContents && mSubCount == 0 &&
                delegateClass && std::strstr(delegateClass, "CollectionViewCell") != nullptr;
            const bool isNavBarBackMask = inNavBar ||
                (mDelegateClass && (std::strstr(mDelegateClass, "BackButton") != nullptr ||
                                    std::strstr(mDelegateClass, "NavigationBar") != nullptr)) ||
                (delegateClass && (std::strstr(delegateClass, "ButtonBarButton") != nullptr ||
                                   std::strstr(delegateClass, "BackButton") != nullptr ||
                                   std::strstr(delegateClass, "NavigationBar") != nullptr));
            if (isPlainRectCellMask || isNavBarBackMask) {
                hiddenCellMasks.emplace_back(current, maskLayer);
            }
            self(self, maskLayer, wx, wy, px, py, inSwitch, inNavBar);
        }
        // Tone down _UIRoundedRectShadowView (modal sheet drop shadow) so it
        // matches native iOS subtlety instead of rendering a heavy dark band.
        if (delegateClass && std::strcmp(delegateClass, "_UIRoundedRectShadowView") == 0) {
            using GetFloat = float (*)(void *, void *);
            using SetFloat = void (*)(void *, void *, float);
            const auto getOp = reinterpret_cast<GetFloat>(lookup(current, "opacity"));
            const auto setOp = reinterpret_cast<SetFloat>(lookup(current, "setOpacity:"));
            const float curOp = getOp ? getOp(current, selector("opacity")) : 1.0f;
            const bool darkMode = IsLayerDarkMode(*this, current);
            const float maxOp = darkMode ? 0.28f : 0.14f;
            if (setOp && curOp > maxOp + 0.01f) {
                WithoutLayerActions actions(*this);
                setOp(current, selector("setOpacity:"), maxOp);
            }
        }
        // iOS 26 concentric corner resolution (UICornerConfiguration) sets
        // masksToBounds=YES and maskedCorners (0x3/0xc/0xf) on insetGrouped
        // UICollectionViewListCells and sheet _UIDropShadowClippingViews, but
        // resolves cornerRadius to 0.0 when the virtual display reports
        // displayCornerRadius=0. Also, CARenderer's Vulkan bridge renders
        // cornerRadius+maskedCorners directly on leaf background layers rather
        // than via offscreen group masks, so propagate the corner radius &
        // maskedCorners onto matching full-size background child layers.
        if (delegateClass && (std::strstr(delegateClass, "CollectionViewCell") != nullptr ||
                              std::strcmp(delegateClass, "_UIDropShadowClippingView") == 0)) {
            const bool isSheet = std::strcmp(delegateClass, "_UIDropShadowClippingView") == 0;
            if (isSheet && pw > 240.0 && ph > 240.0 && !callCount(current, "isHidden")) {
                using GetFloat = float (*)(void *, void *);
                const auto getOp = reinterpret_cast<GetFloat>(lookup(current, "opacity"));
                const float curOp = getOp ? getOp(current, selector("opacity")) : 1.0f;
                if (curOp > 0.90f && displayScale > 0.0) {
                    const float topPx = static_cast<float>(py * displayScale);
                    if (sheetOccluderTopY <= 0.0f || topPx < sheetOccluderTopY) {
                        sheetOccluderTopY = topPx;
                    }
                }
            }
            const auto mtb = callCount(current, "masksToBounds");
            const auto mc = callCount(current, "maskedCorners");
            bool cellHasBgFill = isSheet || (callObject(current, "backgroundColor") != nullptr);
            if (!cellHasBgFill) {
                void *cSubs = callObjectFast(current, layerCls, selSublayers);
                const unsigned long cn = cSubs ? callCountFast(cSubs, getObjectClass(cSubs), selCount) : 0;
                for (unsigned long ci = 0; ci < cn && ci < 4 && !cellHasBgFill; ++ci) {
                    void *ch = callObjects(cSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(ci));
                    if (ch && callObject(ch, "backgroundColor") != nullptr) cellHasBgFill = true;
                    if (!cellHasBgFill && ch) {
                        void *gcSubs = callObject(ch, "sublayers");
                        const unsigned long gcn = gcSubs ? callCount(gcSubs, "count") : 0;
                        for (unsigned long gi = 0; gi < gcn && gi < 3; ++gi) {
                            void *gch = callObjects(gcSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(gi));
                            if (gch && callObject(gch, "backgroundColor") != nullptr) { cellHasBgFill = true; break; }
                        }
                    }
                }
            }
            if (mtb && mc != 0 && ph > 8.0) {
                using GetDouble = double (*)(void *, void *);
                using SetDouble = void (*)(void *, void *, double);
                using SetUInt = void (*)(void *, void *, unsigned long);
                const auto getCR = reinterpret_cast<GetDouble>(lookup(current, "cornerRadius"));
                const double cr = getCR ? getCR(current, selector("cornerRadius")) : 0.0;
                if (cellHasBgFill || cr >= 0.5) {
                const double targetRadius = cr >= 0.5 ? cr : (isSheet ? 38.0 : std::min(26.0, ph * 0.5));
                const unsigned long targetMask = isSheet ? 0x3UL : mc;
                if (!cachedContinuousCurve && lookup(current, "setCornerCurve:")) {
                    cachedContinuousCurve = callObjects(getClass("NSString"), "stringWithUTF8String:", const_cast<char *>("continuous"));
                }
                void *curve = cachedContinuousCurve;
                const auto applyCorner = [&](void *targetLayer, double rad, unsigned long maskBits, bool forceClip = false) {
                    if (!targetLayer) return;
                    const auto getR = reinterpret_cast<GetDouble>(lookup(targetLayer, "cornerRadius"));
                    const double curR = getR ? getR(targetLayer, selector("cornerRadius")) : 0.0;
                    const auto curM = callCount(targetLayer, "maskedCorners");
                    const auto curClip = callCount(targetLayer, "masksToBounds");
                    if (std::fabs(curR - rad) < 0.25 && curM == maskBits && (!forceClip || curClip)) return;
                    WithoutLayerActions actions(*this);
                    if (const auto setCR = reinterpret_cast<SetDouble>(lookup(targetLayer, "setCornerRadius:")))
                        setCR(targetLayer, selector("setCornerRadius:"), rad);
                    if (const auto setMC = reinterpret_cast<SetUInt>(lookup(targetLayer, "setMaskedCorners:")))
                        setMC(targetLayer, selector("setMaskedCorners:"), maskBits);
                    if (curve && lookup(targetLayer, "setCornerCurve:"))
                        callObjects(targetLayer, "setCornerCurve:", curve);
                    if (forceClip && !curClip)
                        callObjects(targetLayer, "setMasksToBounds:", reinterpret_cast<void *>(1));
                };
                applyCorner(current, targetRadius, targetMask, isSheet);
                if (isSheet) {
                    // Also round parent UIDropShadowView if it has a background fill.
                    if (void *sup = callObject(current, "superlayer")) {
                        if (callObject(sup, "backgroundColor") != nullptr) {
                            applyCorner(sup, targetRadius, targetMask, false);
                        }
                    }
                }
                // Propagate to full-size background sublayers (depth 1..2 for cells,
                // depth 1..16 for modal sheets) AND top-aligned wide bar backgrounds
                // (e.g. SwiftUI.UIKitNavigationBar / _UIBarBackground) so no outer
                // rectangular fill wraps the sheet's rounded top corners.
                const int maxDepth = isSheet ? 16 : 2;
                const auto propagate = [&](auto &selfProp, void *parentLayer, int depth) -> void {
                    if (!parentLayer || depth > maxDepth) return;
                    void *subs = callObjectFast(parentLayer, getObjectClass(parentLayer), selSublayers);
                    const unsigned long n = subs ? callCountFast(subs, getObjectClass(subs), selCount) : 0;
                    using GetRectFn = hm::graphics::CGRect (*)(void *, void *);
                    for (unsigned long i = 0; i < n; ++i) {
                        void *ch = callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                        if (!ch) continue;
                        const auto getF = reinterpret_cast<GetRectFn>(lookup(ch, "frame"));
                        const auto cf = getF ? getF(ch, selector("frame")) : hm::graphics::CGRect{};
                        const bool fullSize = cf.size.width >= pw * 0.90 && cf.size.height >= ph * 0.85;
                        const bool topBar = isSheet && cf.size.width >= pw * 0.90 && cf.origin.y <= 6.0 && cf.size.height >= 20.0;
                        if (fullSize || topBar) {
                            if (callObject(ch, "backgroundColor") != nullptr || isSheet) {
                                applyCorner(ch, targetRadius, targetMask, topBar);
                            }
                            selfProp(selfProp, ch, depth + 1);
                        }
                    }
                };
                bool needPropagate = true;
                if (isSheet) {
                    static std::unordered_map<void *, uint64_t> sheetPropSig;
                    const uint64_t sig = (static_cast<uint64_t>(std::lround(pw)) << 32) ^
                                         (static_cast<uint64_t>(std::lround(ph)) << 16) ^
                                         static_cast<uint64_t>(count);
                    auto sit = sheetPropSig.find(current);
                    if (sit != sheetPropSig.end() && sit->second == sig && (thisGeneration & 31u) != 0) {
                        needPropagate = false;
                    } else {
                        if (sheetPropSig.size() > 16) sheetPropSig.clear();
                        sheetPropSig[current] = sig;
                    }
                }
                if (needPropagate) {
                    propagate(propagate, current, 1);
                }
                }
            }
        }
        if (count == 1) {
            using GetDouble = double (*)(void *, void *);
            using SetDouble = void (*)(void *, void *, double);
            using SetUInt = void (*)(void *, void *, unsigned long);
            const auto getCR = reinterpret_cast<GetDouble>(lookup(current, "cornerRadius"));
            const double cr = getCR ? getCR(current, selector("cornerRadius")) : 0.0;
            const auto mtb = callCount(current, "masksToBounds");
            if (cr >= 0.5 && mtb && callObject(current, "backgroundColor") == nullptr &&
                callObject(current, "contents") == nullptr) {
                void *child = callObjects(children, "objectAtIndexedSubscript:", nullptr);
                const char *childCls = child ? getClassName(getObjectClass(child)) : nullptr;
                if (child && childCls && std::strstr(childCls, "GradientLayer") != nullptr) {
                    const auto mc = callCount(current, "maskedCorners");
                    void *curve = lookup(current, "cornerCurve") ? callObject(current, "cornerCurve") : nullptr;
                    WithoutLayerActions actions(*this);
                    if (const auto setCR = reinterpret_cast<SetDouble>(lookup(child, "setCornerRadius:")))
                        setCR(child, selector("setCornerRadius:"), cr);
                    if (const auto setMC = reinterpret_cast<SetUInt>(lookup(child, "setMaskedCorners:")))
                        setMC(child, selector("setMaskedCorners:"), mc);
                    if (curve && lookup(child, "setCornerCurve:"))
                        callObjects(child, "setCornerCurve:", curve);
                    if (lookup(child, "setMasksToBounds:"))
                        callObjects(child, "setMasksToBounds:", reinterpret_cast<void *>(1));
                    if (const auto setParentCR = reinterpret_cast<SetDouble>(lookup(current, "setCornerRadius:")))
                        setParentCR(current, selector("setCornerRadius:"), 0.0);
                    if (lookup(current, "setMasksToBounds:"))
                        callObjects(current, "setMasksToBounds:", nullptr);
                    // Also round same-size solid background superlayer (e.g. SwiftUI._UIGraphicsView)
                    // so its square corners never poke out behind the rounded gradient card.
                    if (void *sup = callObject(current, "superlayer")) {
                        if (callObject(sup, "backgroundColor") != nullptr) {
                            const auto getSupCR = reinterpret_cast<GetDouble>(lookup(sup, "cornerRadius"));
                            const double supCR = getSupCR ? getSupCR(sup, selector("cornerRadius")) : 0.0;
                            if (supCR < 0.5) {
                                if (const auto setSupCR = reinterpret_cast<SetDouble>(lookup(sup, "setCornerRadius:")))
                                    setSupCR(sup, selector("setCornerRadius:"), cr);
                                if (const auto setSupMC = reinterpret_cast<SetUInt>(lookup(sup, "setMaskedCorners:")))
                                    setSupMC(sup, selector("setMaskedCorners:"), mc);
                                if (curve && lookup(sup, "setCornerCurve:"))
                                    callObjects(sup, "setCornerCurve:", curve);
                            }
                        }
                    }
                }
            }
        }
        if (count) {
            const float childOx = wx - modelBx, childOy = wy - modelBy;
            const float childPox = px - presBx, childPoy = py - presBy;
            using SubscriptFn = void *(*)(void *, void *, void *);
            const auto subscriptFn = reinterpret_cast<SubscriptFn>(lookupClassSelector(childrenCls, selSubscript));
            if (subscriptFn) {
                for (unsigned long index = 0; index < count; ++index)
                    self(self, subscriptFn(children, selSubscript, reinterpret_cast<void *>(index)),
                        childOx, childOy, childPox, childPoy, inSwitch, inNavBar);
            }
        }
    };
    hm_ca_glass_take_dirty(); // clear any stale flag before walk
    displayTree(displayTree, layer, 0, 0, 0, 0, false, false);
    hm_ca_glass_set_occluder_top_y(sheetOccluderTopY);
    if (hm_ca_glass_take_dirty()) {
        anyDirty = true;
        hm_frame_schedule_arm_settle(session.frameSchedule);
    }
    if (!backingReady) return false;
    const bool completedAnimations = CompleteExpiredAnimations(*this, expiredAnimations, animMediaTime, thisGeneration);
    if (completedAnimations) {
        // At 90-120 FPS the initial 8 post-tap layout frames finish in ~70ms,
        // well before a ~350ms NavigationStack push/pop transition completes.
        // Re-arm navigation bar & child view controller layout for the next
        // frames so post-transition updates (e.g. restored back button after
        // pop) lay out and repaint immediately without waiting for a touch.
        const auto extendUntil = std::chrono::steady_clock::now() + std::chrono::milliseconds(200);
        if (postInputLayoutUntil < extendUntil) postInputLayoutUntil = extendUntil;
        postCompletionLayoutPending = true;
    }
    if (!anyActiveFiniteAnimation) {
        // Offscreen/detached tracked animations still need frames until their
        // end time so the sweep can complete them.
        if (!gAnimHook.cancelledAnims.empty()) {
            anyActiveFiniteAnimation = true;
        } else {
            for (const auto &kv : gAnimHook.trackedRemovedAnims) {
                if (!kv.second.didStopCalled) { anyActiveFiniteAnimation = true; break; }
            }
        }
    }
    if (anyActiveFiniteAnimation || completedAnimations) {
        anyDirty = true;
        hm_frame_schedule_arm_settle(session.frameSchedule);
    } else if (ranPostCompletionLayout) {
        anyDirty = true;
    }
    session.renderer->walkCheckedPresentationModifiers = true;
    session.renderer->hasPresentationModifiers = anyPresentationModifiers;
    auto &trackFrames = session.renderer->roundedTrackFrames;
    for (auto it = trackFrames.begin(); it != trackFrames.end();) {
        if (it->second.generation != thisGeneration) it = trackFrames.erase(it);
        else ++it;
    }
    {
        for (auto it = lastWindowFrames.begin(); it != lastWindowFrames.end();) {
            if (it->second.generation == thisGeneration) { ++it; continue; }
            markDirty(it->second.rect[0], it->second.rect[1], it->second.rect[2], it->second.rect[3]);
            it = lastWindowFrames.erase(it);
        }
    }
    static std::atomic<unsigned> retireLogs {0};
    if (retireLogs.fetch_add(1, std::memory_order_relaxed) < 40) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRefresh",
            "Walk tree guest=%{public}llu paint=%{public}llu tracked=%{public}zu visited=%{public}u dirtyRects=%{public}zu anyDirty=%{public}d",
            (unsigned long long)session.logicalPid,
            (unsigned long long)(session.scenePaints.load(std::memory_order_relaxed) + 1),
            lastWindowFrames.size(), session.walkVisited.load(std::memory_order_relaxed),
            dirtyRects.size(), int(anyDirty));
    }
    const auto walkDone = std::chrono::steady_clock::now();
    walk.finish();

    // Idle skip: when the walk found no changed layer (frame diff, rasterize
    // or dirty rect) and the surface already holds a frame, the entire
    // flush/render/readback/present sequence would reproduce the identical
    // image at ~140ms per pass. Skip it. A tap in flight (postInput) or an
    // active post-tap countdown always paints, and any real UI change makes
    // the walk produce a dirty rect, so this cannot freeze live content.
    static const bool skipIdleDisabled = [] {
        const char *flag = getenv("HM_CA_NO_IDLE_SKIP");
        return flag && flag[0] == '1';
    }();
    // Countdown convergence: the post-tap countdown (60 updates) keeps
    // painting to cover the shortest possible transition. A SwiftUI toggle
    // settles in 2-3 updates, after which every forced paint is a full
    // ~75-190ms pass reproducing an identical image (measured: paint 4-6).
    // Eight consecutive dirty-free passes: the switch thumb settles against the
    // published animation, and cutting too early froze it at the previous
    // position (four passes gave about 6-7 of 10 correct once publish-all
    // was in; eight gives 10/10 on two cold starts). Override with
    // harmonios-cut-streak for experiments.
    static const unsigned cutStreak = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-cut-streak", "r");
        if (!file) return 8u;
        unsigned value = 8; const bool parsed = std::fscanf(file, "%u", &value) == 1;
        std::fclose(file); return parsed ? value : 8u;
    }();
    // A timer that fired is a real reason to repaint even when no layer reported
    // a dirty rect: a label whose only change is its text reuses the same backing
    // store, so the walk sees nothing moved while the numbers on screen are now
    // stale. Cutting the countdown in that case freezes the display - measured as
    // fifteen idle seconds producing no frames at all while seventeen timer
    // deliveries arrived. So the early cut only applies when the clock did not
    // advance.
    const uint64_t timerDeliveriesForCut =
        session.g_activeProcess ? hm_process_timer_delivery_count(session.g_activeProcess) : 0;
    const bool idleSkipAllowed = !skipIdleDisabled &&
            !forcePresent &&
            !session.guestSurfaceGeometryChanged.load(std::memory_order_acquire) &&
            session.scenePaints.load(std::memory_order_relaxed) > 0 &&
            (session.sceneFramePixels.size() == static_cast<size_t>(width) * height * 4 ||
             session.presentSlot.completed.load(std::memory_order_relaxed) > 0);
    if (hm_ca_renderer_flush_metal_layers()) {
        anyDirty = true;
        markDirty(0, 0, logicalWidth, logicalHeight);
    }
    if (rootBackgroundChanged || forcePresent) markDirty(0, 0, logicalWidth, logicalHeight);
    if (hm_frame_schedule_after_walk(session.frameSchedule, postInput, anyDirty,
            timerDeliveriesForCut, cutStreak, idleSkipAllowed)) {
        session.sceneIdleSkips.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    // CATransaction flush commits the dirty layer tree to the render
    // server (18-39ms on the guest main thread). Measured with the switch
    // ON: flush dropped to 0.0ms but CARenderer's own beginFrame absorbed
    // the work (render 170-1000ms), so the cost merely moved. Flush must
    // stay; the opt-in is kept only to re-check on other fixtures.
    static const bool asyncReadback = [] {
        const char *flag = getenv("HM_CA_SYNC_READBACK");
        return !(flag && flag[0] == '1');
    }();
    static const bool skipFlush = [] {
        const char *flag = getenv("HM_CA_SKIP_FLUSH");
        return flag && flag[0] == '1';
    }();
    // In deferred mode the worker renders the retained layer directly, so
    // the transaction commit is not what feeds it; skip the flush there and
    // see whether beginFrame absorbs the cost as before.
    static const bool skipFlushDeferred = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-skip-flush-deferred", "r");
        if (!file) return false;
        int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file); return parsed ? value == 1 : true;
    }();
    // A switch changes its presentation bitmap during tracking. CARenderer
    // can otherwise present the preceding, unprepared bitmap for one frame.
    const bool switchInput = hasModernSwitch && (session.persistentTouch || postInput ||
        hm_frame_schedule_presentation_bootstrap(session.frameSchedule, 2));
    struct ScopedCellMaskGuard {
        GuestSceneCalls &calls;
        const std::vector<std::pair<void *, void *>> &masks;
        void (*releaseFn)(void *) = nullptr;
        bool active = false;
        ScopedCellMaskGuard(GuestSceneCalls &c, const std::vector<std::pair<void *, void *>> &m)
            : calls(c), masks(m) {
            if (masks.empty()) return;
            const auto retainFn = reinterpret_cast<void *(*)(void *)>(SceneGraphicsSymbol("CFRetain"));
            releaseFn = reinterpret_cast<void (*)(void *)>(SceneGraphicsSymbol("CFRelease"));
            WithoutLayerActions actions(calls);
            for (const auto &[cellLayer, maskLayer] : masks) {
                if (!cellLayer || !maskLayer) continue;
                if (retainFn) {
                    retainFn(cellLayer);
                    retainFn(maskLayer);
                }
                calls.callObjects(cellLayer, "setMask:", nullptr);
            }
            active = true;
        }
        ~ScopedCellMaskGuard() {
            if (!active) return;
            WithoutLayerActions actions(calls);
            for (const auto &[cellLayer, maskLayer] : masks) {
                if (!cellLayer || !maskLayer) continue;
                calls.callObjects(cellLayer, "setMask:", maskLayer);
                if (releaseFn) {
                    releaseFn(maskLayer);
                    releaseFn(cellLayer);
                }
            }
        }
    } scopedCellMaskGuard(*this, hiddenCellMasks);
    const bool needsCommit = rootBackgroundChanged || switchInput || completedAnimations ||
        ranPostCompletionLayout || !hiddenCellMasks.empty();
    if (!skipFlush && (needsCommit || !(skipFlushDeferred && asyncReadback &&
            session.presentSlot.inFlight.load(std::memory_order_acquire) < 2))) {
        RenderPerformancePhase flush("flush");
        callObject(getClass("CATransaction"), "flush");
        // SwiftUI commit handlers and layout-triggered display callbacks run
        // inside CATransaction flush and can populate fresh CABackingStore or
        // CGImage contents right before CARenderer renders. If CARenderer sees
        // a raw CABackingStore for even one frame, Text layers flash upside
        // down until the next frame rasterizes them. Catch any newly updated
        // backing stores immediately before rendering and flush once more.
        bool postFlushUpdated = false;
        const bool skipGlassChecks = session.designCompatActive.load(std::memory_order_relaxed) ||
            !glassPresentGlobally;
        if (anyLayerDirtyOrNew || needsCommit || glassPresentGlobally) {
            void *const selFiltersFast = selector("filters");
            const auto finalizePostFlush = [&](auto &self, void *cur) -> void {
            if (!cur) return;
            void *const cls = getObjectClass(cur);
            const char *lcls = nullptr;
            if (!skipGlassChecks) {
                lcls = getClassName(cls);
                const bool isGlassLayer = lcls && (std::strcmp(lcls, "SwiftUI.SDFLayer") == 0 ||
                    std::strcmp(lcls, "CASDFLayer") == 0 || std::strcmp(lcls, "CABackdropLayer") == 0 ||
                    std::strstr(lcls, "PortalLayer") != nullptr);
                if (isGlassLayer || callObjectFast(cur, cls, selFiltersFast)) {
                    void *del = callObjectFast(cur, cls, selDelegate);
                    const char *delCls = del ? getClassName(getObjectClass(del)) : nullptr;
                    void *subsBefore = isGlassLayer ? callObjectFast(cur, cls, selSublayers) : nullptr;
                    void *firstBefore = (subsBefore && callCountFast(subsBefore, getObjectClass(subsBefore), selCount) > 0)
                        ? callObjects(subsBefore, "objectAtIndexedSubscript:", nullptr) : nullptr;
                    PrepareCompatibleLayer(*this, cur, lcls, delCls);
                    if (isGlassLayer) {
                        void *subsAfter = callObjectFast(cur, cls, selSublayers);
                        void *firstAfter = (subsAfter && callCountFast(subsAfter, getObjectClass(subsAfter), selCount) > 0)
                            ? callObjects(subsAfter, "objectAtIndexedSubscript:", nullptr) : nullptr;
                        if (firstAfter != firstBefore) postFlushUpdated = true;
                    }
                }
            }
            void *children = callObjectFast(cur, cls, selSublayers);
            void *childrenCls = children ? getObjectClass(children) : nullptr;
            const auto count = children ? callCountFast(children, childrenCls, selCount) : 0;
            void *c = callObjectFast(cur, cls, selContents);
            const auto it = lastWindowFrames.find(cur);
            const bool contentsUnchanged = (c && it != lastWindowFrames.end() && it->second.preparedContents == c);
            if (!contentsUnchanged) {
                if (!lcls) lcls = getClassName(cls);
                const bool isShapeLayer = !count && lcls && std::strstr(lcls, "Shape") != nullptr;
                const bool shapePending = isShapeLayer && callObject(cur, "path") &&
                    (callObject(cur, "fillColor") || callObject(cur, "strokeColor") ||
                     GetAssociatedObj(cur, &kShapeRasterPathKey) != callObject(cur, "path"));
                if (c || shapePending) {
                    GuestColorMatrix pmCheck {};
                    uint64_t phCheck = 0;
                    bool pmUnapplied = false;
                    const bool needsMat = ReadPendingColorMatrix(*this, cur, pmCheck, phCheck, pmUnapplied) && pmUnapplied;
                    const bool unchanged = (!needsMat && !shapePending && it != lastWindowFrames.end() && it->second.preparedContents == c);
                    if (!unchanged) {
                        void *del = callObjectFast(cur, cls, selDelegate);
                        void *prefetched = c;
                        bool hasPrefetched = true;
                        PrepareGuestImageLayer(*this, cur, del, lcls, prefetched, hasPrefetched);
                        bool didRast = false;
                        if (!count) {
                            RasterizeBackingStore(*this, cur, didRast, prefetched, hasPrefetched);
                            if (!didRast) {
                                RasterizeShapeLayer(*this, cur, didRast);
                            }
                        }
                        void *after = didRast ? callObjectFast(cur, cls, selContents) : prefetched;
                        if (after != c || didRast) {
                            postFlushUpdated = true;
                            anyDirty = true;
                        }
                        if (it != lastWindowFrames.end()) {
                            it->second.preparedContents = after;
                        }
                    }
                }
            }
            if (count) {
                using SubscriptFn = void *(*)(void *, void *, void *);
                const auto subscriptFn = reinterpret_cast<SubscriptFn>(lookupClassSelector(childrenCls, selSubscript));
                if (subscriptFn) {
                    for (unsigned long idx = 0; idx < count; ++idx) {
                        self(self, subscriptFn(children, selSubscript, reinterpret_cast<void *>(idx)));
                    }
                }
            }
        };
            finalizePostFlush(finalizePostFlush, layer);
        }
        if (postFlushUpdated) {
            callObject(getClass("CATransaction"), "flush");
        }
    }
    const auto flushDone = std::chrono::steady_clock::now();
    const auto priorPaints = session.scenePaints.load(std::memory_order_relaxed);
    // Diagnostics must be explicitly enabled: scenePainting is true during
    // normal refresh and cannot be used as a signal to run this tree walk.
    static const bool auditSwitch = [] {
        const char *flag = std::getenv("HM_CA_SWITCH_AUDIT");
        return flag && flag[0] == '1';
    }();
    if (auditSwitch && (!priorPaints || (postInput && priorPaints % 16 == 1))) {
        AuditSwitchLayers(*this, layer, priorPaints + 1);
    }
    const size_t size = static_cast<size_t>(width) * height * 4;
    char error[512] {};

    // Dirty-region decision: merge the collected rects, cap the count,
    // and fall back to a full frame when the union is most of the screen
    // or no previous full frame exists to compose onto.
    const bool havePreviousFrame = session.scenePaints.load(std::memory_order_relaxed) > 0 &&
        (vkSwapchain || session.sceneFramePixels.size() == size);
    static const bool forceFullReadback = [] {
        const char *flag = getenv("HM_CA_FULL_READBACK");
        return flag && flag[0] == '1';
    }();
    std::vector<uint32_t> regions;
    // A navigation transition contains newly exposed areas and removes
    // layers as the stack changes. Partial update rects cannot describe
    // those old pixels, and can retain a partially transitioned page.
    const bool navigationTransition = postInput || forcePresent || session.walkMoved.load(std::memory_order_relaxed) > 0;
    if (havePreviousFrame && !forceFullReadback && !navigationTransition) {
        // Merge overlapping rects and keep the union bounded.
        std::sort(dirtyRects.begin(), dirtyRects.end());
        std::vector<std::array<uint32_t, 4>> merged;
        for (const auto &r : dirtyRects) {
            bool absorbed = false;
            for (auto &m : merged) {
                const int64_t mx0 = m[0], my0 = m[1], mx1 = m[0] + m[2], my1 = m[1] + m[3];
                const int64_t rx0 = r[0], ry0 = r[1], rx1 = r[0] + r[2], ry1 = r[1] + r[3];
                if (rx0 < mx1 + 8 && ry0 < my1 + 8 && mx0 < rx1 + 8 && my0 < ry1 + 8) {
                    const uint32_t nx0 = std::min(m[0], r[0]), ny0 = std::min(m[1], r[1]);
                    const uint32_t nx1 = std::max(mx1, rx1), ny1 = std::max(my1, ry1);
                    m = {nx0, ny0, nx1 - nx0, ny1 - ny0};
                    absorbed = true;
                    break;
                }
            }
            if (!absorbed) merged.push_back(r);
            if (merged.size() > 4) break;
        }
        uint64_t dirtyArea = 0;
        for (const auto &m : merged) dirtyArea += static_cast<uint64_t>(m[2]) * m[3];
        session.dirtyRectsCollected.store(static_cast<uint32_t>(dirtyRects.size()), std::memory_order_relaxed);
        session.dirtyRectsMerged.store(static_cast<uint32_t>(merged.size()), std::memory_order_relaxed);
        session.dirtyAreaPixels.store(dirtyArea, std::memory_order_relaxed);
        const bool areaOk = dirtyArea * 2 < static_cast<uint64_t>(width) * height;
        session.dirtyVerdict.store(!merged.empty() && merged.size() <= 4 && areaOk ? 2 :
            (!merged.empty() && !areaOk ? 1 : 0), std::memory_order_relaxed);
        if (!merged.empty() && merged.size() <= 4 && areaOk) {
            for (const auto &m : merged) regions.insert(regions.end(), m.begin(), m.end());
        }
        if (!vkSwapchain) {
            hm_frame_schedule_record_walk(session.frameSchedule, !dirtyRects.empty());
        }
    }
    const bool regionRender = !regions.empty();
    const auto regionsStart = std::chrono::steady_clock::now();
    // Async render: when the worker is idle, hand it the retained root
    // layer and let it run beginFrame/render/endFrame under a
    // CATransaction lock, then readback and present. The guest main thread
    // keeps only walk + flush (33-63ms), so its cadence is no longer bound
    // by carender or readback.
    // Default OFF: rendering on the worker while holding CATransaction lock
    // blocks the guest main thread's own CA calls (layoutIfNeeded, event
    // dispatch), so touches stopped being delivered (sceneEventPosted=0).
    // The lock is global, so this design cannot overlap with the main
    // thread's CA use; kept as opt-in for future work with a different
    // synchronisation scheme.
    static const bool asyncRender = [] {
        const char *flag = getenv("HM_CA_ASYNC_RENDER");
        return flag && flag[0] == '1';
    }();
    if (asyncRender && !session.presentSlot.textureBusy.exchange(true, std::memory_order_acq_rel)) {
        if (SubmitRenderJob(session, layer, width, height, logicalWidth, logicalHeight)) {
            using Ms = std::chrono::duration<double, std::milli>;
            const auto paints = session.scenePaints.fetch_add(1, std::memory_order_relaxed) + 1;
            static unsigned asyncRenderLogs = 0;
            if (asyncRenderLogs < 12 || (paints & 0xF) == 2) {
                ++asyncRenderLogs;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                    "Paint stages guest=%{public}llu paint=%{public}llu walk=%{public}.1fms flush=%{public}.1fms render=async regions=%{public}zu present=async success=1",
                    (unsigned long long)session.logicalPid, (unsigned long long)paints,
                    Ms(walkDone - paintStageStart).count(),
                    Ms(flushDone - walkDone).count(), regions.size() / 4);
                session.walkVisited.store(0, std::memory_order_relaxed);
                session.walkPresentation.store(0, std::memory_order_relaxed);
                session.walkMoved.store(0, std::memory_order_relaxed);
                session.walkRasterized.store(0, std::memory_order_relaxed);
                session.dirtyRectsCollected.store(0, std::memory_order_relaxed);
                session.dirtyRectsMerged.store(0, std::memory_order_relaxed);
                session.dirtyAreaPixels.store(0, std::memory_order_relaxed);
            }
            hm_frame_schedule_record_walk(session.frameSchedule, !dirtyRects.empty());
            return true;
        }
        session.presentSlot.textureBusy.store(false, std::memory_order_release);
    }
    // Skip CARenderer swapchain present while a full-screen CAMetalLayer (e.g.
    // Unity / Flutter) is actively presenting directly to the Vulkan swapchain
    // and no UIKit overlay (such as UIAlertController) needs compositing.
    if (!hasUiOverlay) {
        const uint64_t lastDirect = session.lastMetalDirectPresentNs.load(std::memory_order_acquire);
        if (lastDirect != 0) {
            timespec nowTs {};
            if (clock_gettime(CLOCK_MONOTONIC, &nowTs) == 0) {
                const uint64_t nowNs = uint64_t(nowTs.tv_sec) * 1000000000ULL + nowTs.tv_nsec;
                if (nowNs >= lastDirect && (nowNs - lastDirect) < 1000000000ULL) {
                    session.guestSurfaceNeedsPresent.store(false, std::memory_order_release);
                    hm_frame_schedule_record_walk(session.frameSchedule, anyDirty);
                    return true;
                }
            }
        }
    }
    // Zero-copy Vulkan VK_OHOS_surface swapchain present: renders CARenderer
    // into target.texture and copies/blits directly onto the OHNativeWindow
    // swapchain image on the GPU (zero CPU readback, zero mmap/memcpy).
    if (vkSwapchain) {
        const int vkResult = hm_ca_renderer_render_layer_to_swapchain_regions(
            layer, nullptr, width, height, logicalWidth, logicalHeight,
            &hm_harmony_surface_present_vk_texture,
            static_cast<uint32_t>(regions.size() / 4),
            regions.empty() ? nullptr : regions.data(),
            error, sizeof(error));
        if (vkResult == 0) {
            session.guestSurfaceNeedsPresent.store(false, std::memory_order_release);
            const auto renderDoneVk = std::chrono::steady_clock::now();
            timespec doneTs {};
            if (clock_gettime(CLOCK_MONOTONIC, &doneTs) == 0) {
                session.lastPaintEndNs.store(
                    uint64_t(doneTs.tv_sec) * 1000000000ULL + doneTs.tv_nsec,
                    std::memory_order_relaxed);
            }
            session.presentSlot.completed.fetch_add(1, std::memory_order_relaxed);
            gSamplerFirstFramePresented.store(true, std::memory_order_release);
            const auto paints = session.scenePaints.fetch_add(1, std::memory_order_relaxed) + 1;
            // LogPresentedFrame + LogFrameTimeline every 16 frames: Frame timeline
            // prints the newest 32 frame timestamps per call, so every frame's
            // timestamp remains losslessly recorded without per-frame hilog IPC.
            if (paints <= 8 || (paints & 0xF) == 0) {
                LogPresentedFrame(session);
                LogFrameTimeline(session);
            }
            using Ms = std::chrono::duration<double, std::milli>;
            static unsigned vkStageLogs = 0;
            if (vkStageLogs < 12 || (paints & 0xF) == 2) {
                ++vkStageLogs;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                    "Paint stages guest=%{public}llu paint=%{public}llu walk=%{public}.1fms flush=%{public}.1fms render=%{public}.1fms regions=%{public}zu present=vk_swapchain success=1",
                    (unsigned long long)session.logicalPid, (unsigned long long)paints,
                    Ms(walkDone - paintStageStart).count(),
                    Ms(flushDone - walkDone).count(),
                    Ms(renderDoneVk - flushDone).count(), regions.size() / 4);
                session.walkVisited.store(0, std::memory_order_relaxed);
                session.walkPresentation.store(0, std::memory_order_relaxed);
                session.walkMoved.store(0, std::memory_order_relaxed);
                session.walkRasterized.store(0, std::memory_order_relaxed);
                session.dirtyRectsCollected.store(0, std::memory_order_relaxed);
                session.dirtyRectsMerged.store(0, std::memory_order_relaxed);
                session.dirtyAreaPixels.store(0, std::memory_order_relaxed);
            }
            hm_frame_schedule_record_walk(session.frameSchedule, anyDirty);
            return true;
        }
    }
    // Direct GPU-to-SharedBuffer readback (zero Texture::get_bytes): encodes
    // copy_from_texture_to_buffer straight into a pooled HOST_CACHED MTLBuffer
    // on target.queue right after endFrame. The worker waits for that single
    // command buffer and copies directly from buffer.contents() to OHNativeWindow.
    if (asyncReadback && DirectBufferBlitEnabled()) {
        const uint32_t tightStride = width * 4;
        const uint32_t readStride = (tightStride + 63u) & ~63u;
        const uint64_t readbackBuf = AcquireReadbackBuffer(session, width, height, readStride);
        if (readbackBuf) {
            session.presentSlot.inFlight.fetch_add(1, std::memory_order_acq_rel);
            void *copyBuffer = nullptr;
            const int directResult = hm_ca_renderer_render_layer_to_buffer(
                layer, nullptr, width, height, logicalWidth, logicalHeight,
                readbackBuf, readStride, error, sizeof(error), &copyBuffer);
            if (directResult == 0 && copyBuffer &&
                    SubmitReadbackBufferToPresenter(session, readbackBuf,
                        reinterpret_cast<uint64_t>(copyBuffer), width, height, readStride)) {
                session.guestSurfaceNeedsPresent.store(false, std::memory_order_release);
                const auto renderDoneDeferred = std::chrono::steady_clock::now();
                using Ms = std::chrono::duration<double, std::milli>;
                const auto paints = session.scenePaints.fetch_add(1, std::memory_order_relaxed) + 1;
                static unsigned directLogs = 0;
                if (directLogs < 12 || (paints & 0xF) == 2) {
                    ++directLogs;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                        "Paint stages guest=%{public}llu paint=%{public}llu walk=%{public}.1fms flush=%{public}.1fms render=%{public}.1fms regions=%{public}zu present=async success=1",
                        (unsigned long long)session.logicalPid, (unsigned long long)paints,
                        Ms(walkDone - paintStageStart).count(),
                        Ms(flushDone - walkDone).count(),
                        Ms(renderDoneDeferred - flushDone).count(), regions.size() / 4);
                    session.walkVisited.store(0, std::memory_order_relaxed);
                    session.walkPresentation.store(0, std::memory_order_relaxed);
                    session.walkMoved.store(0, std::memory_order_relaxed);
                    session.walkRasterized.store(0, std::memory_order_relaxed);
                    session.dirtyRectsCollected.store(0, std::memory_order_relaxed);
                    session.dirtyRectsMerged.store(0, std::memory_order_relaxed);
                    session.dirtyAreaPixels.store(0, std::memory_order_relaxed);
                }
                hm_frame_schedule_record_walk(session.frameSchedule, !dirtyRects.empty());
                return true;
            }
            if (copyBuffer) hm_metal_objc_command_buffer_release(reinterpret_cast<uint64_t>(copyBuffer));
            RecycleReadbackBuffer(session.presentSlot, readbackBuf, width, height, readStride);
            session.presentSlot.inFlight.fetch_sub(1, std::memory_order_acq_rel);
        }
    }
    // Deferred readback: when the presenter worker is idle, render without
    // copying pixels out and let the worker do getBytes + present. This
    // takes the 25-30ms synchronous readback off the guest main thread.
    // Each submission owns an independent texture snapshot. The worker can
    // read frame N while the single CARenderer starts frame N+1. inFlight
    // caps this pipeline at two, so slow readback cannot build a stale queue.
    if (asyncReadback && !DirectBufferBlitEnabled() &&
            session.presentSlot.inFlight.load(std::memory_order_acquire) < 2) {
        session.presentSlot.inFlight.fetch_add(1, std::memory_order_acq_rel);
        void *renderedTexture = nullptr;
        void *copyBuffer = nullptr;
        const int deferredResult = hm_ca_renderer_render_layer_deferred(layer, nullptr, width, height,
            logicalWidth, logicalHeight, error, sizeof(error), &renderedTexture, &copyBuffer);
        if (deferredResult == 0 && renderedTexture &&
                SubmitTextureToPresenter(session, renderedTexture,
                    reinterpret_cast<uint64_t>(copyBuffer), width, height)) {
            session.guestSurfaceNeedsPresent.store(false, std::memory_order_release);
            const auto renderDoneDeferred = std::chrono::steady_clock::now();
            using Ms = std::chrono::duration<double, std::milli>;
            const auto paints = session.scenePaints.fetch_add(1, std::memory_order_relaxed) + 1;
            static unsigned deferredLogs = 0;
            if (deferredLogs < 12 || (paints & 0xF) == 2) {
                ++deferredLogs;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                    "Paint stages guest=%{public}llu paint=%{public}llu walk=%{public}.1fms flush=%{public}.1fms render=%{public}.1fms regions=%{public}zu present=async success=1",
                    (unsigned long long)session.logicalPid, (unsigned long long)paints,
                    Ms(walkDone - paintStageStart).count(),
                    Ms(flushDone - walkDone).count(),
                    Ms(renderDoneDeferred - flushDone).count(), regions.size() / 4);
                session.walkVisited.store(0, std::memory_order_relaxed);
                session.walkPresentation.store(0, std::memory_order_relaxed);
                session.walkMoved.store(0, std::memory_order_relaxed);
                session.walkRasterized.store(0, std::memory_order_relaxed);
                session.dirtyRectsCollected.store(0, std::memory_order_relaxed);
                session.dirtyRectsMerged.store(0, std::memory_order_relaxed);
                session.dirtyAreaPixels.store(0, std::memory_order_relaxed);
            }
            return true;
        }
        // Deferred path failed: release the guard and fall through to the
        // synchronous render below.
        if (renderedTexture) hm_ca_renderer_release_texture(renderedTexture);
        if (copyBuffer) hm_metal_objc_command_buffer_release(reinterpret_cast<uint64_t>(copyBuffer));
        session.presentSlot.inFlight.fetch_sub(1, std::memory_order_acq_rel);
    }
    session.sceneFramePixels.resize(size);
    const int renderResult = regionRender
        ? hm_ca_renderer_render_layer_region(layer, nullptr, width, height, logicalWidth, logicalHeight,
            session.sceneFramePixels.data(), size, error, sizeof(error),
            static_cast<uint32_t>(regions.size() / 4), regions.data())
        : hm_ca_renderer_render_layer(layer, nullptr, width, height, logicalWidth, logicalHeight,
            session.sceneFramePixels.data(), size, error, sizeof(error));
    if (renderResult != 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "Continuous render failed guest=%{public}llu regions=%{public}zu error=%{public}s",
            (unsigned long long)session.logicalPid, regions.size() / 4, error);
        return false;
    }
    const auto renderDone = std::chrono::steady_clock::now();
    static const bool syncPresent = [] {
        const char *flag = getenv("HM_CA_SYNC_PRESENT");
        return flag && flag[0] == '1';
    }();
    HmRenderSurfaceResult presented {true, "present-queued"};
    if (isHeadless) {
        const uint32_t ctxId = session.publishedContextId.load(std::memory_order_relaxed);
        if (ctxId != 0) {
            hm::graphics::hm_ca_context_publish(
                ctxId,
                static_cast<uint32_t>(session.logicalPid),
                width, height, displayScale,
                session.sceneFramePixels.data(), size);
        }
        presented = {true, "headless-cacontext-published"};
    } else if (syncPresent) {
        presented = hm_harmony_surface_present_layer_snapshot(
            session.sceneFramePixels.data(), size, width, height, width * 4);
    } else if (!SubmitFrameToPresenter(session, width, height)) {
        presented = hm_harmony_surface_present_layer_snapshot(
            session.sceneFramePixels.data(), size, width, height, width * 4);
        // The frame went to the screen on the guest main thread. Record it
        // in the log, so a frame rate measured from the timeline counts the
        // frames of this path as well.
        if (presented.success) {
            LogPresentedFrame(session);
            LogFrameTimeline(session);
        }
    }
    const auto presentDone = std::chrono::steady_clock::now();
    {
        using Ms = std::chrono::duration<double, std::milli>;
        const auto paints = session.scenePaints.load(std::memory_order_relaxed) + 1;
        static unsigned stageLogs = 0;
        if (stageLogs < 10 || (paints & 0xF) == 2) {
            ++stageLogs;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                "Paint stages guest=%{public}llu paint=%{public}llu walk=%{public}.1fms vis=%{public}u pres=%{public}u moved=%{public}u rast=%{public}u dirty=%{public}u/%{public}u/%{public}llu verdict=%{public}d flush=%{public}.1fms render=%{public}.1fms regions=%{public}zu present=%{public}.1fms success=%{public}d",
                (unsigned long long)session.logicalPid, (unsigned long long)paints,
                Ms(walkDone - paintStageStart).count(),
                session.walkVisited.load(std::memory_order_relaxed),
                session.walkPresentation.load(std::memory_order_relaxed),
                session.walkMoved.load(std::memory_order_relaxed),
                session.walkRasterized.load(std::memory_order_relaxed),
                session.dirtyRectsCollected.load(std::memory_order_relaxed),
                session.dirtyRectsMerged.load(std::memory_order_relaxed),
                (unsigned long long)session.dirtyAreaPixels.load(std::memory_order_relaxed),
                session.dirtyVerdict.load(std::memory_order_relaxed),
                Ms(flushDone - walkDone).count(),
                Ms(renderDone - flushDone).count(),
                regions.size() / 4,
                Ms(presentDone - renderDone).count(), presented.success ? 1 : 0);
        }
        session.walkVisited.store(0, std::memory_order_relaxed);
        session.walkPresentation.store(0, std::memory_order_relaxed);
        session.walkMoved.store(0, std::memory_order_relaxed);
        session.walkRasterized.store(0, std::memory_order_relaxed);
        session.dirtyRectsCollected.store(0, std::memory_order_relaxed);
        session.dirtyRectsMerged.store(0, std::memory_order_relaxed);
        session.dirtyAreaPixels.store(0, std::memory_order_relaxed);
    }
    if (!presented.success) return false;
    session.guestSurfaceNeedsPresent.store(false, std::memory_order_release);
    gSamplerFirstFramePresented.store(true, std::memory_order_release);
    const uint64_t paints = session.scenePaints.fetch_add(1, std::memory_order_relaxed) + 1;
    // One native record fits hilog and binds identity/hash/sequence to the
    // actual submitted frame. This also preserves presented/replayed flags.
    const auto frame = hm_frame_diagnostics_for_session(session.logicalPid, 1);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Continuous frame guest=%{public}llu timerReceives=%{public}llu paints=%{public}llu frames=%{public}s",
        (unsigned long long)session.logicalPid,
        (unsigned long long)hm_process_timer_delivery_count(session.g_activeProcess),
        (unsigned long long)paints, frame.c_str());
    return true;
}

namespace {

void RunVpmGlassAndCornerWalk(GuestSceneCalls &calls, void *rootLayer,
    void *&cachedContinuousCurve, float &sheetOccluderTopY,
    uint32_t &glassTouched, uint32_t &cornersPropagated)
{
    if (!rootLayer) return;
    using GetRect = hm::graphics::CGRect (*)(void *, void *);
    using GetFloat = float (*)(void *, void *);
    using GetDouble = double (*)(void *, void *);
    using SetDouble = void (*)(void *, void *, double);
    using SetUInt = void (*)(void *, void *, unsigned long);

    void *const selSublayers = calls.selector("sublayers");
    void *const selCount = calls.selector("count");
    void *const selHidden = calls.selector("isHidden");
    void *const selOpacity = calls.selector("opacity");
    void *const selDelegate = calls.selector("delegate");
    void *const selBounds = calls.selector("bounds");
    void *const selCornerRadius = calls.selector("cornerRadius");
    void *const selMasksToBounds = calls.selector("masksToBounds");
    void *const selMaskedCorners = calls.selector("maskedCorners");
    void *const selSetCornerRadius = calls.selector("setCornerRadius:");
    void *const selSetMaskedCorners = calls.selector("setMaskedCorners:");
    void *const selSetCornerCurve = calls.selector("setCornerCurve:");
    void *const selSetMasksToBounds = calls.selector("setMasksToBounds:");

    const auto applyCorner = [&](void *targetLayer, double rad, unsigned long maskBits, bool forceClip) {
        if (!targetLayer || rad < 0.5) return;
        const auto getR = reinterpret_cast<GetDouble>(calls.lookup(targetLayer, "cornerRadius"));
        const double curR = getR ? getR(targetLayer, selCornerRadius) : 0.0;
        const auto curM = calls.callCount(targetLayer, "maskedCorners");
        const auto curClip = calls.callCount(targetLayer, "masksToBounds");
        if (std::fabs(curR - rad) < 0.25 && curM == maskBits && (!forceClip || curClip)) return;
        if (!cachedContinuousCurve && calls.lookup(targetLayer, "setCornerCurve:")) {
            cachedContinuousCurve = calls.callObjects(calls.getClass("NSString"),
                "stringWithUTF8String:", const_cast<char *>("continuous"));
        }
        WithoutLayerActions actions(calls);
        if (const auto setCR = reinterpret_cast<SetDouble>(calls.lookup(targetLayer, "setCornerRadius:")))
            setCR(targetLayer, selSetCornerRadius, rad);
        if (const auto setMC = reinterpret_cast<SetUInt>(calls.lookup(targetLayer, "setMaskedCorners:")))
            setMC(targetLayer, selSetMaskedCorners, maskBits);
        if (cachedContinuousCurve && calls.lookup(targetLayer, "setCornerCurve:"))
            calls.callObjects(targetLayer, "setCornerCurve:", cachedContinuousCurve);
        if (forceClip && !curClip)
            calls.callObjects(targetLayer, "setMasksToBounds:", reinterpret_cast<void *>(1));
        ++cornersPropagated;
    };

    struct Frame { void *layer; int depth; };
    std::vector<Frame> stack;
    stack.reserve(128);
    stack.push_back({rootLayer, 0});
    uint32_t visited = 0;

    while (!stack.empty() && visited < 1200) {
        const Frame cur = stack.back();
        stack.pop_back();
        void *layer = cur.layer;
        if (!layer || cur.depth > 28) continue;
        ++visited;

        void *layerCls = calls.getObjectClass(layer);
        if (!layerCls) continue;
        if (calls.callCountFast(layer, layerCls, selHidden)) continue;
        const auto getOp = reinterpret_cast<GetFloat>(calls.lookupClassSelector(layerCls, selOpacity));
        const float op = getOp ? getOp(layer, selOpacity) : 1.0f;
        if (op <= 0.01f) continue;

        const char *layerClass = calls.getClassName(layerCls);
        void *del = calls.callObjectFast(layer, layerCls, selDelegate);
        const char *delegateClass = del ? calls.getClassName(calls.getObjectClass(del)) : nullptr;

        // 1. GPU Dual-Kawase Blur / Liquid Glass Sentinel interception for
        //    CABackdropLayer, SwiftUI.SDFLayer, and CASDFLayer.
        if (layerClass &&
            (std::strcmp(layerClass, "CABackdropLayer") == 0 ||
             std::strcmp(layerClass, "CASDFLayer") == 0 ||
             std::strstr(layerClass, "SDFLayer") != nullptr)) {
            PrepareCompatibleLayer(calls, layer, layerClass, delegateClass);
            ++glassTouched;
        }

        // 2. Rounded-corner repair & propagation:
        //    (a) Fix iOS 26/27 UICornerConfiguration cornerRadius=0 on Cells & Sheets.
        //    (b) Propagate cornerRadius + maskedCorners + masksToBounds from any
        //        clipping container (including Home Screen Weather/Calendar Widgets
        //        and CALayerHost wrappers) to matching full-size child layers so
        //        CARenderer clips leaf fills/hosts cleanly without 90-degree corners.
        const auto mtb = calls.callCountFast(layer, layerCls, selMasksToBounds);
        if (mtb) {
            const auto getB = reinterpret_cast<GetRect>(calls.lookupClassSelector(layerCls, selBounds));
            const auto b = getB ? getB(layer, selBounds) : hm::graphics::CGRect{};
            const double pw = b.size.width, ph = b.size.height;
            if (std::isfinite(pw) && std::isfinite(ph) && pw > 20.0 && ph > 20.0) {
                const auto getCR = reinterpret_cast<GetDouble>(calls.lookupClassSelector(layerCls, selCornerRadius));
                double cr = getCR ? getCR(layer, selCornerRadius) : 0.0;
                unsigned long mc = calls.callCountFast(layer, layerCls, selMaskedCorners);
                const bool isSheet = delegateClass && std::strcmp(delegateClass, "_UIDropShadowClippingView") == 0;
                const bool isCell = delegateClass && std::strstr(delegateClass, "CollectionViewCell") != nullptr;
                if ((isSheet || isCell) && mc != 0 && cr < 0.5) {
                    cr = isSheet ? 38.0 : std::min(26.0, ph * 0.5);
                    if (isSheet) mc = 0x3UL;
                    applyCorner(layer, cr, mc, isSheet);
                }
                if (isSheet && pw > 240.0 && ph > 240.0 && op > 0.90f) {
                    hm::graphics::CGRect rpx {};
                    double sc = 1.0;
                    if (ComputeLayerWindowRectPx(calls, layer, rpx, sc)) {
                        const float topPx = static_cast<float>(rpx.origin.y);
                        if (sheetOccluderTopY <= 0.0f || topPx < sheetOccluderTopY) {
                            sheetOccluderTopY = topPx;
                        }
                    }
                }
                if (cr >= 4.0 && mc != 0) {
                    const int maxPropDepth = isSheet ? 8 : 4;
                    const auto propagate = [&](auto &selfProp, void *parent, int pDepth) -> void {
                        if (!parent || pDepth > maxPropDepth) return;
                        void *pSubs = calls.callObject(parent, "sublayers");
                        const unsigned long pn = pSubs ? calls.callCount(pSubs, "count") : 0;
                        for (unsigned long i = 0; i < pn && i < 16; ++i) {
                            void *ch = calls.callObjects(pSubs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                            if (!ch || calls.callCount(ch, "isHidden")) continue;
                            void *chCls = calls.getObjectClass(ch);
                            const auto getCB = reinterpret_cast<GetRect>(calls.lookupClassSelector(chCls, selBounds));
                            const auto cb = getCB ? getCB(ch, selBounds) : hm::graphics::CGRect{};
                            const bool fullMatch = std::fabs(cb.size.width - pw) <= 6.0 &&
                                                   std::fabs(cb.size.height - ph) <= 6.0;
                            const char *chName = chCls ? calls.getClassName(chCls) : nullptr;
                            const bool isHost = chName && std::strcmp(chName, "CALayerHost") == 0;
                            if (fullMatch) {
                                const bool hasBgOrContent = isHost ||
                                    calls.callObject(ch, "backgroundColor") != nullptr ||
                                    calls.callObject(ch, "contents") != nullptr;
                                if (hasBgOrContent) {
                                    applyCorner(ch, cr, mc, true);
                                }
                                selfProp(selfProp, ch, pDepth + 1);
                            }
                        }
                    };
                    propagate(propagate, layer, 1);
                }
            }
        }

        void *subs = calls.callObjectFast(layer, layerCls, selSublayers);
        const unsigned long n = subs ? calls.callCountFast(subs, calls.getObjectClass(subs), selCount) : 0;
        for (unsigned long i = n; i > 0; --i) {
            void *ch = calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i - 1));
            if (ch) stack.push_back({ch, cur.depth + 1});
        }
    }
}

void VpmGlassAndCornerBeforeWaiting(void *, uint64_t, void *)
{
    GuestX18Guard x18Guard;
    static thread_local uint64_t lastRunNs = 0;
    uint64_t nowNs = 0;
    hm_guest_clock(nullptr, 0, &nowNs);
    if (lastRunNs != 0 && nowNs > lastRunNs && (nowNs - lastRunNs) < 33000000ULL) {
        return;
    }
    lastRunNs = nowNs;

    auto *previousProbe = activeProbe;
    const bool previousInspecting = inspectingUiSnapshot;
    sigjmp_buf jump;
    if (sigsetjmp(jump, 1) == 0) {
        activeProbe = &jump;
        inspectingUiSnapshot = true;

        GuestSceneCalls calls {};
        void *uiAppCls = calls.getClass("UIApplication");
        void *app = uiAppCls ? calls.callObject(uiAppCls, "sharedApplication") : nullptr;
        if (!app) {
            activeProbe = previousProbe;
            inspectingUiSnapshot = previousInspecting;
            return;
        }

        static thread_local void *cachedContinuousCurve = nullptr;
        static thread_local uint64_t cachedGuestBegin = 0;
        if (cachedGuestBegin != CurrentSession().g_guestBegin) {
            cachedGuestBegin = CurrentSession().g_guestBegin;
            cachedContinuousCurve = nullptr;
        }

        float sheetOccluderTopY = 0.0f;
        uint32_t glassTouched = 0;
        uint32_t cornersPropagated = 0;
        uint32_t windowsWalked = 0;

        auto walkWindowArray = [&](void *wins) {
            if (!wins) return;
            const unsigned long wc = calls.callCount(wins, "count");
            for (unsigned long i = 0; i < wc && i < 16; ++i) {
                void *win = calls.callObjects(wins, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                if (!win || calls.callCount(win, "isHidden")) continue;
                void *rootLayer = calls.callObject(win, "layer");
                if (!rootLayer) continue;
                ++windowsWalked;
                RunVpmGlassAndCornerWalk(calls, rootLayer, cachedContinuousCurve,
                    sheetOccluderTopY, glassTouched, cornersPropagated);
            }
        };

        void *wins = calls.callObject(app, "windows");
        walkWindowArray(wins);
        if (windowsWalked == 0) {
            if (void *scenes = calls.callObject(app, "connectedScenes")) {
                if (void *sceneArr = calls.callObject(scenes, "allObjects")) {
                    const unsigned long sc = calls.callCount(sceneArr, "count");
                    for (unsigned long si = 0; si < sc && si < 8; ++si) {
                        void *scene = calls.callObjects(sceneArr, "objectAtIndexedSubscript:", reinterpret_cast<void *>(si));
                        if (!scene) continue;
                        if (calls.lookup(scene, "windows")) {
                            walkWindowArray(calls.callObject(scene, "windows"));
                        }
                    }
                }
            }
        }

        if (sheetOccluderTopY > 0.0f) {
            hm_ca_glass_set_occluder_top_y(sheetOccluderTopY);
        } else {
            hm_ca_glass_set_occluder_top_y(0.0f);
        }

        static std::atomic<uint32_t> s_passLogs {0};
        if ((glassTouched > 0 || cornersPropagated > 0) && s_passLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                "VPM glass/corner pass pid=%{public}llu wins=%{public}u glass=%{public}u corners=%{public}u",
                static_cast<unsigned long long>(CurrentSession().logicalPid),
                windowsWalked, glassTouched, cornersPropagated);
        }
    }
    activeProbe = previousProbe;
    inspectingUiSnapshot = previousInspecting;
}

} // namespace

void InstallVpmGlassAndCornerObserver()
{
    using GetMainLoop = void *(*)();
    using ObserverCallback = void (*)(void *, uint64_t, void *);
    using CreateObserver = void *(*)(void *, uint64_t, uint8_t, int64_t, ObserverCallback, void *);
    using AddObserver = void (*)(void *, void *, void *);

    const auto getMainLoop = reinterpret_cast<GetMainLoop>(SceneGraphicsSymbol("CFRunLoopGetMain"));
    const auto createObserver = reinterpret_cast<CreateObserver>(SceneGraphicsSymbol("CFRunLoopObserverCreate"));
    const auto addObserver = reinterpret_cast<AddObserver>(SceneGraphicsSymbol("CFRunLoopAddObserver"));
    auto *commonModes = reinterpret_cast<void **>(SceneGraphicsSymbol("kCFRunLoopCommonModes"));
    if (!getMainLoop || !createObserver || !addObserver || !commonModes || !*commonModes) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosGlass",
            "VPM glass/corner observer skipped (missing CFRunLoop symbols) pid=%{public}llu",
            static_cast<unsigned long long>(CurrentSession().logicalPid));
        return;
    }
    SyncCurrentGuestX18();
    void *loop = getMainLoop();
    if (!loop) return;
    const auto cb = reinterpret_cast<ObserverCallback>(hm_pac_sign_pointer(
        reinterpret_cast<uint64_t>(&VpmGlassAndCornerBeforeWaiting), 0, 0));
    // Run at kCFRunLoopBeforeWaiting (1 << 5) with order 1999900 — immediately
    // before CATransaction commits at order 2000000.
    SyncCurrentGuestX18();
    void *obs = createObserver(nullptr, (1ULL << 5), 1, 1999900, cb, nullptr);
    if (!obs) return;
    SyncCurrentGuestX18();
    addObserver(loop, obs, *commonModes);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
        "Installed VPM glass/corner BeforeWaiting observer pid=%{public}llu",
        static_cast<unsigned long long>(CurrentSession().logicalPid));
}
} // namespace hm::probe
#endif
